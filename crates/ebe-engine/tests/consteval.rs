//! End-to-end tests for compile-time evaluation: extended `consteval`, local `const` items,
//! range-pattern constants, `const fn`, `const { ... }` blocks, `const_assert`, fuel limits,
//! and pure-const `static` promotion.

mod common;

use common::{Workspace, diagnostics, errors, render};

fn run_single(src: &str) -> String {
    let ws = Workspace::single(src);
    let engine = ws.engine();
    let result = engine.build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let out = std::process::Command::new(exe).output().unwrap();
    assert!(
        out.status.success(),
        "program exited with {:?}\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn extended_consteval_ops_and_projections() {
    let out = run_single(
        r#"
struct Point { x: i32, y: i32 }

const MASK_U8: u8 = !0;
const LOW_NIBBLE: u8 = !0x0F;
const NEG_ONE: i32 = !0;
const SHORT_AND: bool = false && (1 / 0 == 0);
const SHORT_OR: bool = true || (1 / 0 == 0);
const PICKED: i32 = if SHORT_OR { 42 } else { 0 };
const ORIGIN: Point = Point { x: 3, y: 4 };
const MOVED: Point = Point { x: 10, ..ORIGIN };
const OX: i32 = ORIGIN.x;
const MY: i32 = MOVED.y;
const POWERS: [u32; 4] = [1, 10, 100, 1000];
const HUNDRED: u32 = POWERS[2];
const PT_SIZE: usize = size_of::<Point>();
const PT_ALIGN: usize = align_of::<Point>();
const SLICE_NUMS: [i32] = [7, 8, 9];

fn main() {
    println("{} {} {} {} {} {}", MASK_U8, LOW_NIBBLE, NEG_ONE, SHORT_AND, SHORT_OR, PICKED);
    println("{} {} {} {} {} {} {}", OX, MY, MOVED.x, HUNDRED, PT_SIZE, PT_ALIGN, SLICE_NUMS[1]);
}
"#,
    );
    assert_eq!(out, "255 240 -1 false true 42\n3 4 10 100 8 4 8\n");
}

#[test]
fn local_consts_and_range_pattern_consts() {
    let out = run_single(
        r#"
const LOW: i32 = 10;
const HIGH: i32 = 20;

fn classify(x: i32) -> i32 {
    const MID: i32 = 15;
    match x {
        0..=LOW => 1,
        LOW..=MID => 2,
        MID..=HIGH => 3,
        _ => 4,
    }
}

fn main() {
    const N: usize = 4;
    let arr: [i32; N] = [5; N];
    println("{} {} {} {} {}", classify(5), classify(12), classify(18), classify(25), arr[3]);
}
"#,
    );
    assert_eq!(out, "1 2 3 4 5\n");
}

#[test]
fn const_fn_and_const_blocks_and_const_assert() {
    let out = run_single(
        r#"
const fn fact(n: i32) -> i32 {
    let mut acc = 1;
    let mut i = 2;
    while i <= n {
        acc = acc * i;
        i = i + 1;
    }
    acc
}

const fn make_squares() -> [i32; 5] {
    let mut out = [0; 5];
    let mut i: usize = 0;
    while i < 5 {
        out[i] = (i * i) as i32;
        i = i + 1;
    }
    out
}

const FACT5: i32 = fact(5);
const SQUARES: [i32; 5] = make_squares();

fn double_size<T>() -> usize {
    const_assert(size_of::<T>() >= 4, "type too small");
    const { size_of::<T>() * 2 }
}

fn main() {
    const_assert(FACT5 == 120, "bad factorial");
    let v = const { fact(6) + 1 };
    println("{} {} {} {}", FACT5, SQUARES[4], v, double_size::<i64>());
}
"#,
    );
    assert_eq!(out, "120 16 721 16\n");
}

#[test]
fn const_purity_and_const_assert_and_fuel_errors() {
    // 1. Calling non-const fn in const context
    let diags = errors(
        r#"
fn runtime_fn() -> i32 { 1 }
const fn bad() -> i32 { runtime_fn() }
fn main() { let _ = bad(); }
"#,
    );
    assert!(
        diags.contains("cannot call non-const function `runtime_fn` in a constant context"),
        "{diags}"
    );

    // 2. Capturing runtime local inside const block
    let diags = errors(
        r#"
fn main() {
    let x = 5;
    let _ = const { x + 1 };
}
"#,
    );
    assert!(diags.contains("cannot use runtime variable `x` inside a `const` block"), "{diags}");

    // 3. Failing const_assert
    let ws = Workspace::single(
        r#"
fn main() {
    const_assert(1 + 1 == 3, "math broke");
}
"#,
    );
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("const_assert failed: math broke"), "{text}");

    // 4. Infinite loop hits fuel limit cleanly
    let ws = Workspace::single(
        r#"
const fn spin() -> i32 {
    let mut x = 0;
    while true {
        x = x + 1;
    }
    x
}
const X: i32 = spin();
fn main() { println("{}", X); }
"#,
    );
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("step limit"), "{text}");
}

#[test]
fn pure_const_static_promotion() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            r#"
static LIMIT: i32 = 42;
static BYTES: [u8; 3] = [10, 20, 30];
static TEXT: str = include_str("hello.txt");

fn main() {
    println("{} {} {}", LIMIT, BYTES[2], TEXT);
}
"#,
        ),
        ("src/hello.txt", "hi"),
    ]);
    let engine = ws.engine();
    let result = engine.build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let out = std::process::Command::new(exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42 30 hi\n");
}

#[test]
fn generic_impl_associated_consts() {
    let out = run_single(
        r#"
struct Wrapper<T> { v: T }

impl<T> Wrapper<T> {
    pub const SIZE: usize = size_of::<T>();
    pub const DOUBLE: usize = size_of::<T>() * 2;
    fn size_from_self() -> usize { Self::SIZE }
}

fn main() {
    println(
        "{} {} {} {}",
        Wrapper::<u8>::SIZE,
        Wrapper::<i64>::SIZE,
        Wrapper::<i64>::DOUBLE,
        Wrapper::<u32>::size_from_self(),
    );
}
"#,
    );
    assert_eq!(out, "1 8 16 4\n");
}

#[test]
fn math_functions_run_during_constant_evaluation() {
    let out = run_single(
        r#"
use core::math;

const ROOT: f64 = math::sqrt(2.0);
const ANGLE: f64 = math::sin(math::FRAC_PI_2);
const fn length(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

fn main() {
    assert((ROOT * ROOT - 2.0).abs() < 1e-15);
    assert((ANGLE - 1.0).abs() < 1e-15);
    assert_eq(length(3.0, 4.0), 5.0);
    println("ok");
}
"#,
    );
    assert_eq!(out, "ok\n");
}

/// Array lengths that name constants which only running code works out.
#[test]
fn lengths_that_running_code_works_out() {
    let out = run_single(
        r#"
struct Fields { bytes: [u8; SIZE], fives: [u8; FIVE as usize] }

const SIZE: usize = size_of::<i64>();
const FLOATS: usize = 2;
const BYTES: usize = FLOATS * size_of::<f32>();
const QUAD: [u8; BYTES * 4] = [0; BYTES * 4];

const fn five() -> i32 {
    5
}

const FIVE: i32 = five();

struct Matrix<T> { value: T }

impl<T> Matrix<T> {
    const SIDE: i32 = 3;
}

const SIDE: usize = Matrix::<i32>::SIDE as usize;

trait Counted {
    const COUNT: usize = twice(2);
}

const fn twice(x: usize) -> usize {
    x * 2
}

struct Item;

impl Counted for Item {}

const COUNT: usize = Item::COUNT;

fn main() {
    let fields = Fields { bytes: [0; SIZE], fives: [0; 5] };
    let side = [0u8; SIDE];
    let count = [0u8; COUNT];
    println("{} {} {} {} {}", fields.bytes.len(), fields.fives.len(), QUAD.len(), side.len(), count.len());
    match 5 {
        FIVE => println("five"),
        _ => println("another"),
    }
    const_assert(five() == 5, "not five");
}
"#,
    );
    assert_eq!(out, "8 5 32 3 4\nfive\n");
}

/// What the compiler evaluates has no result that does not fit its type, whatever way the
/// evaluation is reached. There is one error for each mistake.
#[test]
fn compile_time_overflow_and_unknown_values_are_errors() {
    let out = "constant out of range for `i32`";
    let cases: &[(&str, &[&str])] = &[
        (
            "const fn big() -> i32 { 1000 * 1000000000 }\nconst X: i32 = big();\nfn main() {}",
            &[out],
        ),
        ("fn main() { println(\"{}\", const { 1000 * 1000000000 }); }", &[out]),
        (
            "struct G<T> { x: T }\nimpl<T> G<T> { const E: i32 = 1000 * 1000000000; }\n\
             fn main() { println(\"{} {}\", G::<i32>::E, G::<u8>::E); }",
            &[out],
        ),
        ("const fn neg(a: i32) -> i32 { -a }\nconst X: i32 = neg(i32::MIN);\nfn main() {}", &[out]),
        (
            "const fn div(a: i32) -> i32 { i32::MIN / a }\nconst X: i32 = div(-1);\nfn main() {}",
            &[out],
        ),
        (
            "struct C;\nimpl C { const M: i32 = C::N; const N: i32 = C::M; }\nfn main() { println(\"{}\", [0; C::M as usize].len()); }",
            &["constant `C::M` depends on itself"],
        ),
        (
            "struct S { a: [u8; N] }\nconst N: usize = size_of::<S>();\nfn main() {}",
            &["cannot determine the type for `size_of`/`align_of` in a constant"],
        ),
        (
            "trait Tr { const BYTES: usize = twice(2); }\nconst fn twice(x: usize) -> usize { x * 2 }\n\
             struct Flat;\nimpl Tr for Flat {}\nconst QUAD: [u8; Flat::BYTES * 4] = [0; Flat::BYTES * 4];\nfn main() {}",
            &["the value of `Flat::BYTES` is not known here"],
        ),
        (
            "trait Tr { fn make() -> i32 { 1 } }\nstruct A;\nimpl Tr for A {}\n\
             fn f<T: Tr + ?Sized>(_x: &T) -> i32 { T::make() }\n\
             fn main() { let b: Box<dyn Tr> = Box::new(A); println(\"{}\", f(&*b)); }",
            &["`make` has no `self`"],
        ),
    ];
    for (source, expected) in cases {
        let found = diagnostics(source);
        assert_eq!(found.matches(": Error: ").count(), expected.len(), "{source}\n{found}");
        for expected in *expected {
            assert!(found.contains(expected), "{source}\n{found}");
        }
    }
}

#[test]
fn wrapping_methods_wrap_while_compiling() {
    let out = run_single(
        r#"
const fn mix(x: u64) -> u64 {
    x.wrapping_mul(u64::MAX).wrapping_add(u64::MAX)
}

const fn over() -> (u8, bool) {
    250u8.overflowing_add(10)
}

const MIXED: u64 = mix(3);
const OVER: (u8, bool) = over();

fn main() {
    println("{} {} {}", MIXED, OVER.0, OVER.1);
    println("{}", const { i32::MAX.wrapping_add(1) });
}
"#,
    );
    assert_eq!(out, "18446744073709551612 4 true\n-2147483648\n");
}
