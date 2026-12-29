//! `core::json`: what a test inside the program cannot check, a JSON error returned from
//! `main` and a compile error. The rest is tested in `core/json/json_test.ebe`.

mod common;

use common::{errors, run};

#[test]
fn a_program_can_report_a_json_error_from_main() {
    let out = run(r#"
use core::json;

#[reflect]
struct Config { port: u16 }

enum AppError { Json(json::Error) }

fn main() -> Result<(), AppError> {
    let config = json::from_str::<Config>("{\"port\": 70000}")?;
    println("{}", config.port);
    Ok(())
}
"#);
    assert_eq!(out.code, 1);
    assert_eq!(out.stdout, "");
    assert!(
        out.stderr.contains("Json(the number does not fit in a `u16` at line 1, column 10)"),
        "{}",
        out.stderr
    );
}

#[test]
fn only_reflect_types_have_json() {
    let out = errors(
        r#"
use core::json;

struct Hidden { n: i32 }

fn main() {
    println("{}", json::to_string(&Hidden { n: 1 }).is_ok());
}
"#,
    );
    assert!(
        out.contains("cannot describe the type `Hidden`: `Hidden` is not marked `#[reflect]`"),
        "{out}"
    );
}
