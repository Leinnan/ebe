//! What is said of a type parameter that nothing settles, and of an associated type named
//! where there is no spelling for it. What the bounds of impls and functions do settle is
//! tested in `tests/lang`.

mod common;

use common::{errors, run};

const PREAMBLE: &str = "struct W<I, T> { inner: I, prev: Option<T> }
trait Named { fn name() -> str; }
trait Sh { fn s(&self) -> i32 { 1 } }
impl<I: Iterator, T: Named> Sh for W<I, T> {}
struct S<T> { v: Option<T> }
impl<T: Named> S<T> { fn n(&self) -> i32 { 1 } }
fn f<T: Named>(x: Option<T>) -> str { T::name() }
fn g<T: Named>() -> str { T::name() }
fn need<X: Sh>(x: X) {}
";

#[test]
fn a_type_that_has_to_be_said() {
    let cases = [
        (
            "println(\"{}\", W { inner: 0..3, prev: None }.s());",
            "cannot infer `T` of `W<_, T>`; give `prev` a type",
        ),
        (
            "let w = W { inner: 0..3, prev: None }; println(\"{}\", w.s());",
            "cannot infer `T` of `W<_, T>`; give `prev` a type",
        ),
        ("println(\"{}\", S { v: None }.n());", "cannot infer `T` of `S<T>`; give `v` a type"),
        ("println(\"{}\", f(None));", "cannot infer `T` of `f`; give `x` a type"),
        ("let n = None; println(\"{}\", f(n));", "cannot infer `T` of `f`; give `n` a type"),
        ("println(\"{}\", g());", "cannot infer `T` of `g`; write it, as in `g::<..>()`"),
        // no type in the place of the unknown one would do
        ("need(S { v: None });", "`S<_>` does not implement `Sh`, which `need` asks of `X`"),
        (
            "println(\"{}\", W { inner: 5, prev: None }.s());",
            "`W<i32, _>` does not implement `Sh`: `i32` does not implement `Iterator`",
        ),
    ];
    for (body, message) in cases {
        let program = format!("{PREAMBLE}fn main() {{ {body} }}\n");
        let out = errors(&program);
        let found: Vec<&str> = out.lines().filter(|l| l.contains(": Error: ")).collect();
        assert_eq!(found, [format!("src/main.ebe:10: Error: {message}")], "{body}");
    }
}

#[test]
fn a_type_nothing_asks_about_stays_unsaid() {
    let out = run("fn len<T: Clone>(v: Option<T>) -> usize { 1 }\n\
         fn main() { println(\"{} {} {} {}\", len(None), None.is_none(), None, Vec::new().len()); }\n");
    assert_eq!(out.stdout, "1 true None 0\n");
}

#[test]
fn an_associated_type_of_a_type_that_is_not_a_parameter() {
    let preamble = "struct Pairs<I> { i: I }
trait Src { type Out; }
impl<I> Src for Pairs<I> { type Out = I; }
";
    let advice = "an associated type is named through a type parameter, as in `I::Out`; write the type \
                  that the impl gives for `Out`";
    let cases = [
        ("fn a(x: Pairs<i32>::Out) {}", format!("cannot find type `Pairs::Out`: {advice}")),
        (
            "fn a(x: <Pairs<i32> as Src>::Out) {}",
            format!("there is no `<Type as Trait>::Out` in Ebe: {advice}"),
        ),
        (
            "fn a(x: Option<<Pairs<i32> as Src>::Out>) {}",
            format!("there is no `<Type as Trait>::Out` in Ebe: {advice}"),
        ),
    ];
    for (item, message) in cases {
        let out = errors(&format!("{preamble}{item}\nfn main() {{}}\n"));
        let found: Vec<&str> = out.lines().filter(|l| l.contains(": Error: ")).collect();
        assert_eq!(found, [format!("src/main.ebe:4: Error: {message}")], "{item}");
    }
    // a shift after a cast is not taken for the start of one
    let out = run("fn main() { let x = 3u8; println(\"{}\", x as u32 << 2); }\n");
    assert_eq!(out.stdout, "12\n");
}
