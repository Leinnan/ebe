//! `core::cli`: `parse_or_exit`, which ends the program. Parsing itself is tested in
//! `core/cli/cli_test.ebe`.

mod common;

use common::run_with;

#[test]
fn parse_or_exit_ends_the_program() {
    let program = r#"
use core::cli;

/// Greets people.
#[reflect]
#[version("1.0")]
struct Args {
    /// Who to greet
    #[positional]
    name: String,
    #[short("t")]
    #[default("1")]
    times: u32,
}

fn main(args: Vec<String>) {
    let args: Args = cli::parse_or_exit(args.as_slice());
    let mut i = 0;
    while i < args.times {
        println("hello {}", args.name);
        i += 1;
    }
}
"#;
    let out = run_with(program, &["-t", "2", "Ada"], "");
    assert_eq!((out.stdout.as_str(), out.code), ("hello Ada\nhello Ada\n", 0));
    let out = run_with(program, &["--version"], "");
    assert_eq!((out.stdout.as_str(), out.code), ("app 1.0\n", 0));
    let out = run_with(program, &["--help"], "");
    assert!(
        out.stdout.starts_with("Greets people.\n\nUsage: app [OPTIONS] <NAME>\n"),
        "{}",
        out.stdout
    );
    assert_eq!(out.code, 0);
    let out = run_with(program, &["-t", "x", "Ada"], "");
    assert_eq!(out.code, 2);
    assert!(
        out.stderr.starts_with("error: invalid value 'x' for '--times': not a whole number"),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
}
