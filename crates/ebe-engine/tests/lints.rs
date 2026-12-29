//! The levels of warnings: `#[allow]`, `[lints]` in `ebe.toml`, and the codes they name.

mod common;

use common::{Workspace, render};
use ebe_engine::{Code, Engine, Severity, View};

fn manifest(lints: &str) -> String {
    format!("[package]\nname = \"app\"\n\n[lints]\n{lints}")
}

/// A project of one program whose items mostly exist to carry an attribute, not to be used.
fn unused_on_purpose(main: &str) -> Workspace {
    Workspace::with_manifest(&manifest("dead-code = \"allow\"\n"), &[("src/main.ebe", main)])
}

/// Every diagnostic of the workspace, as `path:line: Severity: message` lines.
fn checked(ws: &Workspace, engine: &Engine) -> String {
    let result = ebe_engine::BuildResult {
        diagnostics: engine.diagnostics(View::Disk),
        ..Default::default()
    };
    render(&ws.root, &result)
}

const WARNED: &str = r#"fn main() {
    let unused = 1;
    let mut fixed = 2;
    println("{}", fixed);
}
"#;

#[test]
fn each_level_of_a_lint() {
    let ws = Workspace::single(WARNED);
    let engine = ws.engine();
    assert_eq!(
        checked(&ws, &engine),
        "src/main.ebe:2: Warning: unused variable `unused`; name it `_unused` if that is intended\n\
         src/main.ebe:3: Warning: variable `fixed` does not need to be `mut`\n"
    );
    ws.write("ebe.toml", &manifest("unused-variable = \"allow\"\nunneeded-mut = \"deny\"\n"));
    engine.sync_disk();
    assert_eq!(
        checked(&ws, &engine),
        "src/main.ebe:3: Error: variable `fixed` does not need to be `mut`\n"
    );
    ws.write("ebe.toml", &manifest("unused-variable = \"warn\"\nunneeded-mut = \"allow\"\n"));
    engine.sync_disk();
    assert_eq!(
        checked(&ws, &engine),
        "src/main.ebe:2: Warning: unused variable `unused`; name it `_unused` if that is intended\n"
    );
}

#[test]
fn a_level_changes_without_a_recheck() {
    let ws = Workspace::single(WARNED);
    let engine = ws.engine();
    let built = engine.build();
    assert!(built.output.is_some() && !built.has_errors(), "{}", render(&ws.root, &built));
    ws.write("ebe.toml", &manifest("unused-variable = \"deny\"\n"));
    engine.sync_disk();
    engine.reset_counters();
    let denied = engine.build();
    assert!(denied.has_errors() && denied.output.is_none(), "{}", render(&ws.root, &denied));
    let c = engine.counters();
    assert_eq!((c.checked, c.objects, c.instances), (0, 0, 0), "{c:?}");
    ws.write("ebe.toml", "[package]\nname = \"app\"\n");
    engine.sync_disk();
    engine.reset_counters();
    let again = engine.build();
    assert!(again.output.is_some() && !again.has_errors(), "{}", render(&ws.root, &again));
    let c = engine.counters();
    assert_eq!((c.checked, c.objects, c.instances), (0, 0, 0), "{c:?}");
    // and a new process finds the same, from the cache
    drop(engine);
    ws.write("ebe.toml", &manifest("unused-variable = \"deny\"\n"));
    let engine = ws.engine();
    assert!(engine.build().has_errors());
    assert_eq!(engine.counters().checked, 0);
}

/// A build that reuses the last one without checking again keeps the levels.
#[test]
fn a_reused_build_keeps_the_warnings() {
    let ws = Workspace::single(WARNED);
    let engine = ws.engine();
    let first = engine.build();
    let again = engine.build();
    assert_eq!(render(&ws.root, &first), render(&ws.root, &again));
    assert_eq!(
        again.diagnostics.values().flatten().filter(|d| d.severity == Severity::Warning).count(),
        2
    );
}

#[test]
fn allow_on_each_kind_of_item() {
    let ws = unused_on_purpose(EACH_ITEM);
    assert_eq!(checked(&ws, &ws.engine()), "");
    // without the attributes, the program has warnings for them to cover
    let bare: Vec<&str> =
        EACH_ITEM.lines().filter(|line| !line.trim_start().starts_with("#[allow")).collect();
    ws.write("src/main.ebe", &bare.join("\n"));
    let out = checked(&ws, &ws.engine());
    assert!(!out.contains("Error"), "{out}");
    assert_eq!(out.lines().count(), 14, "{out}");
}

const EACH_ITEM: &str = r#"#[allow(unused-import, reason = "kept for later")]
use core::io;

#[deprecated]
fn old() -> i32 { 1 }

#[deprecated]
const OLD: i32 = 1;

#[allow(deprecated)]
const C: i32 = OLD;

#[allow(deprecated)]
static S: i32 = OLD + 1;

#[deprecated]
struct Old {}

#[allow(deprecated)]
type Alias = Old;

#[allow(deprecated)]
struct Holds {
    field: Old,
}

struct Field {
    #[allow(deprecated)]
    field: Old,
}

#[allow(deprecated)]
enum Either {
    One(Old),
}

enum Variant {
    #[allow(deprecated)]
    One(Old),
}

#[allow(avoidable-padding)]
struct Padded { a: bool, b: u64, c: bool }

#[allow(large-enum-variant)]
enum Large { None, Some([u64; 64]) }

#[allow(deprecated)]
trait Named {
    fn name(&self) -> i32 { old() }
}

trait Method {
    #[allow(unused-variable)]
    fn method(&self) { let x = 1; }
}

struct Thing {}

#[allow(unused-variable)]
impl Thing {
    fn a(&self) { let x = 1; }
}

impl Thing {
    #[allow(unused-variable, unneeded-mut)]
    fn b(&self, mut p: i32) { let x = p; }

    #[allow(deprecated)]
    const D: i32 = OLD;
}

#[allow(unused-variable)]
fn whole(a: i32) {}

fn main() {
    #[allow(unused-variable)]
    let x = 1;
    #[allow(unused-variable)]
    {
        let y = 2;
    }
    match 1 {
        #[allow(unused-variable)]
        n => {}
    }
    #[allow(unreachable)]
    match true {
        true => {}
        false => {}
        _ => {}
    }
}
"#;

/// `#[allow]` covers what it is on and nothing else, and only the warnings it names.
#[test]
fn allow_covers_only_its_item_and_its_codes() {
    let ws = unused_on_purpose(
        r#"#[allow(unneeded-mut)]
fn a() { let x = 1; }

#[allow(unused-variable)]
fn b() {}

fn main() {
    #[allow(unused-variable)]
    let y = 1;
    let z = 2;
}
"#,
    );
    assert_eq!(
        checked(&ws, &ws.engine()),
        "src/main.ebe:2: Warning: unused variable `x`; name it `_x` if that is intended\n\
         src/main.ebe:10: Warning: unused variable `z`; name it `_z` if that is intended\n"
    );
}

#[test]
fn allow_wins_over_a_denied_lint() {
    let ws = Workspace::with_manifest(
        &manifest("unused-variable = \"deny\"\n"),
        &[("src/main.ebe", "#[allow(unused-variable)]\nfn main() { let x = 1; }\n")],
    );
    assert_eq!(checked(&ws, &ws.engine()), "");
}

#[test]
fn what_is_wrong_in_an_allow() {
    let ws = unused_on_purpose(
        r#"#[allow(unused-variabel)]
fn a() {}

#[allow(mismatched-types)]
fn b() {}

#[allow(unused-variable, reason = 1)]
fn c() {}

#[allow]
fn d() {}

#[allow(reason = "none named")]
fn e() {}

#[allow(broken-doc-link)]
fn f() {}

struct S {
    #[allow(nonsense)]
    a: i32,
}

fn main() {
    #[allow(a = b)]
    let _x = 1;
}
"#,
    );
    assert_eq!(
        checked(&ws, &ws.engine()),
        "src/main.ebe:1: Error: `unused-variabel` is not a warning code; did you mean `unused-variable`?\n\
         src/main.ebe:4: Error: `mismatched-types` is the code of an error, and only warnings have levels\n\
         src/main.ebe:7: Error: `reason` takes a string: `reason = \"..\"`\n\
         src/main.ebe:10: Error: `#[allow]` names the warnings it covers: `#[allow(unused-variable)]`\n\
         src/main.ebe:13: Error: `#[allow]` names the warnings it covers: `#[allow(unused-variable)]`\n\
         src/main.ebe:16: Error: `#[allow]` cannot cover `broken-doc-link`, which `ebe doc` reports: set it in `[lints]` of ebe.toml\n\
         src/main.ebe:20: Error: `nonsense` is not a warning code\n\
         src/main.ebe:25: Error: expected a warning code, such as `unused-variable`\n"
    );
}

#[test]
fn unknown_names_in_lints_are_errors_at_their_place() {
    let text = manifest("unused-variabel = \"deny\"\nno-method = \"allow\"\n");
    let ws = Workspace::with_manifest(&text, &[("src/main.ebe", "fn main() {}\n")]);
    let engine = ws.engine();
    assert_eq!(
        checked(&ws, &engine),
        "ebe.toml:6: Error: `[lints]`: `no-method` is the code of an error, and only warnings have levels\n\
         ebe.toml:5: Error: `[lints]`: `unused-variabel` is not a warning code; did you mean `unused-variable`?\n"
    );
    ws.write("ebe.toml", &manifest("unused-variable = \"forbid\"\n"));
    let error = ebe_engine::read_manifest(&ws.root).unwrap_err();
    assert!(error.contains("forbid") && error.contains("deny"), "{error}");
}

/// Neither a dependency's `[lints]` nor the project's reaches a dependency's code.
#[test]
fn lints_are_for_the_project_only() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"lib\" }\n\n[lints]\nunused-variable = \"deny\"\n",
        &[
            ("src/main.ebe", "use lib::f;\nfn main() { f(); }\n"),
            ("lib/ebe.toml", "[package]\nname = \"lib\"\n\n[lints]\nnonsense = \"deny\"\n"),
            ("lib/src/lib.ebe", "pub fn f() { let x = 1; }\n"),
        ],
    );
    assert_eq!(checked(&ws, &ws.engine()), "");
}

/// A denied lint fails the build, and everything that would be reported is reported with it:
/// what is only found once a generic function meets its types too.
#[test]
fn a_denied_lint_hides_nothing() {
    let main = r#"struct Handle { fd: i32 }
impl Drop for Handle { fn drop(&mut self) {} }

fn dup<T>(t: &T) -> T { t.clone() }

fn main() {
    let unused = 1;
    let h = Handle { fd: 3 };
    println("{}", dup(&h).fd);
}
"#;
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let without = checked(&ws, &engine);
    assert!(without.contains("Error: cannot clone a value of type `Handle`"), "{without}");
    ws.write("ebe.toml", &manifest("unused-variable = \"deny\"\n"));
    engine.sync_disk();
    let denied = without.replace(":7: Warning:", ":7: Error:");
    assert_eq!(checked(&ws, &engine), denied);
    let built = engine.build();
    assert!(built.output.is_none());
    assert_eq!(render(&ws.root, &built), denied);
}

#[test]
fn a_denied_lint_stops_the_tests_and_the_build() {
    let ws = Workspace::with_manifest(
        &manifest("unused-variable = \"deny\"\n"),
        &[("src/main.ebe", "#[test]\nfn t() {}\nfn main() { let x = 1; }\n")],
    );
    let engine = ws.engine();
    let built = engine.build();
    assert!(built.output.is_none() && built.has_errors());
    let tests = engine.build_tests(Default::default());
    assert!(tests.output.is_none() && tests.has_errors());
}

/// An `#[allow]` typed in an editor counts before the file is saved.
#[test]
fn allow_in_an_unsaved_buffer() {
    let ws = Workspace::single("fn main() {\n    let x = 1;\n}\n");
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    let warnings = |engine: &Engine| engine.diagnostics(View::Editor).values().flatten().count();
    assert_eq!(warnings(&engine), 1);
    engine.set_overlay(
        &path,
        "#[allow(unused-variable)]\nfn main() {\n    let x = 1;\n}\n".to_string(),
    );
    assert_eq!(warnings(&engine), 0);
    engine.clear_overlay(&path);
    assert_eq!(warnings(&engine), 1);
}

/// `#[allow]` changes nothing but the warnings: on the last expression of a block, that
/// expression is still the value of the block.
#[test]
fn allow_on_the_value_of_a_block() {
    let ws = Workspace::single(
        r#"#[deprecated]
fn old() -> i32 { 1 }

fn call() -> i32 { #[allow(deprecated)] old() }

fn branch(b: bool) -> i32 {
    #[allow(unused-variable)]
    if b {
        let q = 1;
        3
    } else {
        4
    }
}

fn main() {
    let nested = {
        {
            #[allow(deprecated)] #[allow(unused-variable)]
            match old() {
                n => {
                    let unused = 0;
                    #[allow(deprecated)]
                    old() + n
                }
            }
        }
    };
    let closure = |x: i32| -> i32 { #[allow(deprecated)] { old() + x } };
    let arm = match 1 {
        _ => { #[allow(deprecated)] old() }
    };
    println("{} {} {} {} {} {}", call(), branch(true), branch(false), nested, closure(10), arm);
}
"#,
    );
    assert_eq!(checked(&ws, &ws.engine()), "");
    let out = common::run_workspace(&ws);
    assert_eq!((out.stdout.as_str(), out.code), ("1 3 4 2 11 1\n", 0), "{}", out.stderr);
}

/// The attribute covers the value of the block and no more of it.
#[test]
fn allow_on_a_value_covers_the_value_only() {
    let ws = Workspace::single(
        r#"#[deprecated]
fn old() -> i32 { 1 }

fn f() -> i32 {
    let a = old();
    #[allow(deprecated)]
    old() + a
}

fn main() { println("{}", f()); }
"#,
    );
    assert_eq!(checked(&ws, &ws.engine()), "src/main.ebe:5: Warning: `old` is deprecated\n");
}

#[test]
fn other_attributes_on_the_value_of_a_block_and_an_allow_on_nothing() {
    let value = "cannot be the value of its block";
    for attrs in ["#[cfg(os = \"macos\")]", "#[allow(deprecated)] #[cfg(os = \"macos\")]"] {
        let ws =
            Workspace::single(&format!("fn f() -> i32 {{ {attrs} 1 }}\n\nfn main() {{ f(); }}\n"));
        let out = checked(&ws, &ws.engine());
        assert!(out.contains(value), "{attrs}: {out}");
    }
    let ws = Workspace::single(
        "fn main() {\n    let x = 1;\n    println(\"{}\", x);\n    #[allow(unused-variable)]\n}\n",
    );
    let out = checked(&ws, &ws.engine());
    assert!(out.contains("Error"), "{out}");
}

#[test]
fn every_warning_code_is_documented() {
    let docs = include_str!("../../../docs/language/tests-and-docs.md");
    let table = docs.split("## Warnings").nth(1).expect("a section about warnings");
    for code in Code::WARNINGS {
        assert!(
            table.contains(&format!("\n| `{}` |", code.as_str())),
            "`{}` is not in the table",
            code.as_str()
        );
    }
}
