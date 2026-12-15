//! End-to-end tests for compile-time evaluation: extended `consteval`, local `const` items,
//! range-pattern constants, `const fn`, `const { ... }` blocks, `const_assert`, fuel limits,
//! and pure-const `static` promotion.

mod common;

use common::{Workspace, errors, render};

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
    assert!(diags.contains("cannot call non-const function `runtime_fn` in a constant context"), "{diags}");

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
