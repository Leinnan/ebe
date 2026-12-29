//! Code nested as deeply as the parser allows is checked, lowered and compiled with the
//! stacks the compiler's threads have; deeper code is one error, not a crash.

mod common;

use common::{Workspace, render};

/// Build on a thread with `stack` bytes.
fn build_with_stack(stack: usize, main: String) -> (bool, String) {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let ws = Workspace::single(&main);
            let engine = ws.engine();
            let result = engine.build();
            let ok = result.output.as_ref().is_some_and(|exe| {
                let out = std::process::Command::new(exe).output().unwrap();
                String::from_utf8_lossy(&out.stdout).trim() == "1"
            });
            (
                ok,
                format!(
                    "{}{}",
                    render(&ws.root, &result),
                    result.error.clone().unwrap_or_default()
                ),
            )
        })
        .unwrap()
        .join()
        .unwrap()
}

fn parens(n: usize) -> String {
    format!("fn main() {{ let x = {}1{}; println(\"{{}}\", x); }}\n", "(".repeat(n), ")".repeat(n))
}

fn sums(n: usize) -> String {
    format!("fn main() {{ let x = 1{}; println(\"{{}}\", x - {n}); }}\n", " + 1".repeat(n))
}

fn blocks(n: usize) -> String {
    format!(
        "fn main() {{ let x = {}1{}; println(\"{{}}\", x); }}\n",
        "{ ".repeat(n),
        " }".repeat(n)
    )
}

fn ifs(n: usize) -> String {
    format!(
        "fn main() {{ let x = {}1{}; println(\"{{}}\", x); }}\n",
        "if true { ".repeat(n),
        " } else { 0 }".repeat(n)
    )
}

/// Even on a thread with 2 MiB of stack, the least any thread that compiles has (the default
/// of Rust's test threads; the daemon's have 16 MiB).
#[test]
fn code_at_the_limit_builds() {
    let stack = 2 << 20;
    for (what, main) in
        [("parens", parens(500)), ("sums", sums(500)), ("blocks", blocks(160)), ("ifs", ifs(120))]
    {
        let (ok, text) = build_with_stack(stack, main);
        assert!(ok, "{what}: {text}");
    }
}

#[test]
fn code_past_the_limit_is_one_error() {
    for main in [parens(100_000), sums(100_000), blocks(100_000)] {
        let (ok, text) = build_with_stack(2 << 20, main);
        assert!(!ok);
        assert_eq!(text.matches("nested too deeply").count(), 1, "{text}");
    }
}
