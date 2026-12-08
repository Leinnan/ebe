//! What the compiler rejects in patterns, operators, constants, views, ordering and
//! formatting. How they behave when a program runs is tested in `tests/lang/src/basics`.

mod common;

use common::{diagnostics, errors};

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

#[test]
fn pattern_rules() {
    let out = diagnostics(
        r#"
enum Shape { Circle(i32), Square(i32), Empty }

fn main() {
    let shape = Shape::Empty;
    match &shape {
        Shape::Circle(r) | Shape::Square(r) => {}
        Shape::Empty => {}
    }
    match &shape {
        Shape::Circle(r) if *r > 0 => {}
        Shape::Square(_) | Shape::Empty => {}
    }
    match 5 {
        9..=1 => {}
        1..2.5 => {}
        _ => {}
    }
    match 'x' {
        'a'..'a' => {}
        1..=3 => {}
        _ => {}
    }
    let owned = Some(String::from("x"));
    match owned {
        Some(s) if s.len() > 0 => {}
        _ => {}
    }
    match 3 {
        1 | 2 => {}
        2 | 1 => {}
        _ if true => {}
    }
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:7: Error: the alternatives of a `|` pattern cannot bind variables\n\
         src/main.ebe:10: Error: non-exhaustive patterns: `Circle(..)` is not covered\n\
         src/main.ebe:15: Error: this range pattern is empty: its start is not below its end\n\
         src/main.ebe:16: Error: a range pattern needs integer or character literals at both ends\n\
         src/main.ebe:20: Error: this range pattern is empty: its start is not below its end\n\
         src/main.ebe:21: Error: mismatched pattern: expected `char`, found a range of `i32`\n\
         src/main.ebe:26: Error: an arm with a guard cannot move `s` out of the matched value; match on a reference instead (for example `match &value`)\n\
         src/main.ebe:29: Error: non-exhaustive patterns: not all possible values are covered; add a `_` arm\n\
         src/main.ebe:31: Warning: unreachable pattern: earlier arms already cover it\n"
    );
}

#[test]
fn bit_assignment_needs_an_integer_or_bool() {
    let out = errors("fn main() {\n    let mut f = 1.5;\n    f &= 2.0;\n    let mut s = \"a\";\n    s <<= 1;\n}\n");
    assert_contains(&out, ":3: Error: this operator needs an integer or `bool`, found `f64`");
    assert_contains(&out, ":5: Error: expected an integer, found `str`");
}

#[test]
fn constant_expressions() {
    let out = diagnostics(
        r#"
const A: i32 = B + 1;
const B: i32 = A + 1;
const C: i32 = 1 / 0;
const D: u8 = 200 + 100;
const E: i32 = missing * 2;
const F: i32 = 1.5 + 2;
const G: i32 = compute();
const H: i32 = i32::BIGGEST;
struct S { a: [u8; 0 - 1], b: [u8; 1.5] }

fn compute() -> i32 { 1 }

fn main() {
    let n = 3;
    let a = [0; n];
    println("{}", i32::SMALLEST);
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Error: `B` is not a usable constant\n\
         src/main.ebe:3: Error: constant `A` depends on itself\n\
         src/main.ebe:4: Error: division by zero in a constant\n\
         src/main.ebe:5: Error: constant out of range for `u8`\n\
         src/main.ebe:6: Error: cannot find constant `missing`\n\
         src/main.ebe:7: Error: `+` cannot be applied to a float and an integer\n\
         src/main.ebe:8: Error: a constant must be a constant expression: literals, other constants and operators\n\
         src/main.ebe:9: Error: `i32` has no constant named `BIGGEST`\n\
         src/main.ebe:10: Error: an array length cannot be negative\n\
         src/main.ebe:10: Error: an array length must be an integer\n\
         src/main.ebe:16: Error: cannot find constant `n`\n\
         src/main.ebe:17: Error: `i32` has no constant named `SMALLEST`\n"
    );
}

#[test]
fn enums_with_numbers() {
    let out = diagnostics(
        r#"
enum Mixed { A = 1, B(i32) }
enum Twice { A = 1, B = 1 }
enum Wrong { A = "one", B = 1.5 }
enum Shape { Circle(f64), Empty }

fn main() {
    let s = Shape::Empty;
    let n = s as i32;
    let p = 1 as Twice;
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Error: only an enum whose variants all have no fields can give them numbers\n\
         src/main.ebe:3: Error: variants `A` and `B` have the same number, 1\n\
         src/main.ebe:4: Error: the number of a variant must be an integer\n\
         src/main.ebe:4: Error: the number of a variant must be an integer\n\
         src/main.ebe:9: Error: cannot cast `Shape` to `i32`\n\
         src/main.ebe:10: Error: cannot cast `i32` to `Twice`\n"
    );
}

#[test]
fn slicing_and_mutable_views() {
    let out = diagnostics(
        r#"
fn write(values: [mut i32]) { values[0] = 1; }
fn read_only(values: [i32]) { values[0] = 1; }

fn main() {
    let v: Vec<i32> = Vec::new();
    write(v.as_mut_slice());
    write(v.as_slice());
    let a = [1, 2, 3];
    write(a.as_mut_slice());
    let part = v[1..];
    part[0] = 1;
    let n = 5;
    let bad = n[1..2];
    let open = v[1..=];
    let wrong = v["a".."b"];
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:3: Error: cannot assign to data behind a `[T]` view; only a `[mut T]` can be written through\n\
         src/main.ebe:7: Error: cannot borrow as mutable `v`: it is not declared `mut`\n\
         src/main.ebe:8: Error: mismatched types: expected `[mut i32]`, found `[i32]`\n\
         src/main.ebe:10: Error: cannot borrow as mutable `a`: it is not declared `mut`\n\
         src/main.ebe:12: Error: cannot assign to data behind a `[T]` view; only a `[mut T]` can be written through\n\
         src/main.ebe:14: Error: type `i32` cannot be sliced\n\
         src/main.ebe:15: Error: a range with `..=` needs an end\n\
         src/main.ebe:16: Error: mismatched types: expected `usize`, found `str`\n\
         src/main.ebe:16: Error: mismatched types: expected `usize`, found `str`\n"
    );
}

#[test]
fn every_type_has_an_order() {
    let out = errors("fn f() {}\nfn main() {\n    let p: *i32 = null();\n    let a = p < p;\n    let b = f < f;\n}\n");
    assert_contains(&out, ":4: Error: ordering comparison is not supported for type `*i32`");
    assert_contains(&out, ":5: Error: ordering comparison is not supported for type `fn()`");
}

#[test]
fn format_specifiers() {
    let out = diagnostics(
        r#"
fn main() {
    println("{:x}", "text");
    println("{:.2}", 5);
    println("{0}", 1);
    println("{:q}", 1);
    println("{", 1);
    println("}");
    println("{:>}", 1);
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:3: Error: expected an integer, found `str`\n\
         src/main.ebe:4: Error: a precision such as `{:.2}` needs a float, found `i32`\n\
         src/main.ebe:5: Error: invalid format string: `{0}` is not a placeholder; use `{}` or a specifier such as `{:>8}`, `{:05}`, `{:.2}` or `{:x}`\n\
         src/main.ebe:6: Error: invalid format string: `{:q}` is not a placeholder; use `{}` or a specifier such as `{:>8}`, `{:05}`, `{:.2}` or `{:x}`\n\
         src/main.ebe:7: Error: invalid format string: a `{` without its `}` (write `{{` for a literal brace)\n\
         src/main.ebe:8: Error: invalid format string: a `}` without its `{` (write `}}` for a literal brace)\n"
    );
}

#[test]
fn the_else_of_a_let_must_not_finish() {
    let out = errors(
        r#"
fn main() {
    let Some(x) = Some(1) else { println("no") };
    println("{}", x);
}
"#,
    );
    assert!(out.contains("the `else` of a `let` must not finish"), "{out}");
}

#[test]
fn breaks_and_continues_must_name_a_loop_that_can_take_them() {
    let out = errors(
        "fn main() {\n    while true {\n        break 1;\n    }\n    loop {\n        break 'nowhere;\n    }\n    continue;\n    let x = loop {\n        if true {\n            break 1;\n        }\n        break;\n    };\n    let y = loop {\n        if true {\n            break 1;\n        }\n        break \"two\";\n    };\n}\n",
    );
    assert_contains(&out, ":3: Error: only a `loop` can be left with a value");
    assert_contains(&out, ":6: Error: no loop around this is labelled `'nowhere`");
    assert_contains(&out, ":8: Error: `continue` outside of a loop");
    assert_contains(&out, ":13: Error: this `break` leaves the loop without a value, where others give a `i32`");
    assert_contains(&out, ":19: Error: mismatched types");
    let out = errors("fn main() {\n    'a: {\n        let x = 1;\n    }\n}\n");
    assert_contains(&out, "a label goes before `loop`, `while` or `for`");
}

#[test]
fn constants_of_structs_and_arrays_are_checked() {
    let out = errors(
        "struct P { x: i32, y: i32 }\nstruct H { p: *u8 }\nconst A: P = P { x: 1 };\nconst B: [i32; 3] = [1, 2];\nconst C: Vec<i32> = Vec::new();\nconst D: H = H { p: null() };\nconst E: P = P { x: 1, y: 2, z: 3 };\nconst F: [u8; 2] = [1, 300];\nconst G: P = P { x: 1, y: 2 };\nfn main() {\n    G.x = 5;\n    match G {\n        G => {}\n    }\n}\n",
    );
    assert_contains(&out, ":3: Error: field `y` is missing");
    assert_contains(&out, ":4: Error: 2 elements, where a `[i32; 3]` has 3");
    assert_contains(&out, ":5: Error: a constant cannot be a `Vec<i32>`, which cleans up after itself");
    assert_contains(&out, ":6: Error: a constant cannot hold a `*u8`");
    assert_contains(&out, ":7: Error: `P` has no field `z`");
    assert_contains(&out, ":8: Error: 300 is out of range for `u8`");
    assert_contains(&out, ":11: Error: cannot assign to a constant");
    assert_contains(&out, ":13: Error: a constant of a struct, enum, tuple or array type cannot be a pattern");
}

#[test]
fn struct_update_takes_only_what_it_may() {
    let out = errors(
        "enum E { V { a: i32, b: i32 } }\nstruct S { a: i32, b: i32 }\nfn main() {\n    let e = E::V { a: 1, ..E::V { a: 2, b: 3 } };\n    let s = S { a: 1, b: 2 };\n    let t = S { a: 2, ..s, };\n    let u = S { a: 2, ..5 };\n}\n",
    );
    assert_contains(&out, ":4: Error: `..` takes the other fields of a struct; an enum variant must name all of its fields");
    assert_contains(&out, ":6: Error: `..base` must come last, without a comma after it");
    assert_contains(&out, ":7: Error: mismatched types");
    let out = errors(
        "struct Name { text: String }\nimpl Drop for Name {\n    fn drop(&mut self) {}\n}\nstruct Holder { n: Name, k: i32 }\nstruct Outer { inner: Holder }\nfn main() {\n    let n = Name { text: String::new() };\n    let _m = Name { ..n };\n    let o = Outer { inner: Holder { n: Name { text: String::new() }, k: 1 } };\n    let _h = Holder { k: 2, ..o.inner };\n    let s = Holder { n: Name { text: String::new() }, k: 1 };\n    let _t = Holder { k: 3, ..s };\n    let _k = s.k;\n    let _n = Name { text: String::new(), ..n };\n}\n",
    );
    assert_contains(&out, ":9: Error: `..` cannot move fields out of `Name` because it has a `drop` method");
    assert_contains(&out, ":11: Error: cannot move a field of type `Holder` out of its parent");
    assert_contains(&out, ":14: Error: use of moved value `s`");
    assert!(!out.contains(":15:"), "naming every field takes nothing from the base:\n{out}");
}

#[test]
fn constants_of_an_impl_are_checked() {
    let out = errors(
        "struct B<T> { v: T }\nimpl<T> B<T> {\n    const N: i32 = 1;\n}\ntrait Shape {\n    const SIDES: i32;\n}\nstruct M { a: i32 }\nimpl M {\n    const K: i32 = 2;\n    const K: i32 = 3;\n    const len: i32 = 1;\n    fn len(&self) -> i32 { 1 }\n}\nfn main() {\n    let m = M { a: 1 };\n    let n = m.K();\n    let x = M::NOPE;\n}\n",
    );
    assert_contains(&out, ":3: Error: a constant is one value, so it belongs in an impl of one type, without type parameters");
    assert_contains(&out, ":6: Error: a trait cannot have constants yet");
    assert_contains(&out, ":11: Error: constant `K` is defined more than once");
    assert_contains(&out, ":12: Error: `len` is defined more than once");
    assert_contains(&out, ":17: Error: `K` is a constant, not a method; use it as `M::K`");
    assert_contains(&out, ":18: Error: no variant or associated function named `NOPE` found for type `M`");
}

#[test]
fn type_aliases_are_checked() {
    let out = errors(
        "type A = Vec<A>;\ntype Two<K, V> = Map<K, V>;\ntype Bound<T: Clone> = Vec<T>;\ntype Meters = f32;\ntype Txt = Clone;\nfn f(m: Two<i32>) {}\nfn main() {\n    let x = Meters::MAX;\n    let t = Two::<i32>::new();\n}\n",
    );
    assert_contains(&out, ":1: Error: type alias `A` stands for a type that names it again");
    assert_contains(&out, ":3: Error: a type alias cannot have bounds");
    assert_contains(&out, ":5: Error: `Clone` is a trait, not a type");
    assert_contains(&out, ":6: Error: type alias `Two` takes 2 generic arguments but 1 was supplied");
    assert_contains(&out, ":8: Error: type alias `Meters` stands for `f32`, which is not a struct or an enum");
    assert_contains(&out, ":9: Error: type alias `Two` takes 2 generic argument(s), found 1");
}

#[test]
fn cfg_predicates_are_checked() {
    let out = errors(
        "#[cfg(debug_assertions)]\nfn a() {}\n#[cfg(os = \"plan9\")]\nfn b() {}\n#[cfg(not(unix, windows))]\nfn c() {}\n\
         #[cfg(maybe(unix))]\nfn d() {}\n#[cfg(feature = \"x\")]\nfn e() {}\nstruct S {\n    #[cfg(test)]\n    f: i32,\n}\n\
         #[cfg(all(unix, not(windows)), any(os = \"macos\", os = \"linux\", os = \"windows\"))]\nfn kept() -> i32 { 1 }\n\
         #[cfg(not(all()))]\nfn kept() -> i32 { 2 }\nfn main() {\n    let x = kept();\n    let d = debug_assertions(1);\n}\n",
    );
    assert_contains(&out, ":1: Error: `debug_assertions` is not known before code is generated");
    assert_contains(&out, ":3: Error: unknown `os` `\"plan9\"`");
    assert_contains(&out, ":5: Error: `not(..)` takes one predicate");
    assert_contains(&out, ":7: Error: unknown `#[cfg]` combinator `maybe(..)`");
    assert_contains(&out, ":9: Error: unknown feature `x`: this package's ebe.toml has no `[features]`");
    assert_contains(&out, ":12: Error: tests live in `_test.ebe` files");
    assert_contains(&out, ":21: Error:");
    assert!(!out.contains(":19:"), "{out}");
}

#[test]
fn simd_is_for_the_core_library() {
    let out = errors(
        "use core::simd::F32x4;\n#[copy]\n#[simd]\nstruct V { x: f32, y: f32, z: f32, w: f32 }\nfn main() {\n    \
         let a = simd_add::<F32x4>(F32x4::ONE, F32x4::ONE);\n    let b = F32x4::splat(2.0) * F32x4::ONE;\n}\n",
    );
    assert_contains(&out, ":4: Error: `#[simd]` is for the types of the core library");
    assert_contains(&out, ":6: Error: `simd_add` is for the core library");
    assert!(!out.contains(":7:"), "{out}");
}

#[test]
fn from_number_is_for_enums_whose_variants_hold_nothing() {
    let out = errors(
        "enum E { A, B }\nenum F { X(i32), Y }\nfn main() {\n    let a = E::from_number(1.5);\n    let b = F::from_number(1);\n    let c = E::from_number(1, 2);\n}\n",
    );
    assert_contains(&out, ":4: Error: mismatched types");
    assert_contains(&out, ":5: Error:");
    assert_contains(&out, ":6: Error: `from_number` takes one number but 2 were supplied");
}

#[test]
fn an_underscore_type_cannot_be_left_in_a_signature() {
    let out = errors("fn f(x: _) -> i32 { 1 }\nfn main() {\n    let a: Vec<_> = Vec::new();\n}\n");
    assert_contains(&out, ":1: Error: `_` is a type to be worked out, which a signature cannot leave open");
    assert_contains(&out, ":3: Error: cannot infer the type of `a`");
}

#[test]
fn only_the_core_library_gives_views_methods() {
    let out = errors("impl<T> [T] {\n    fn second(self) -> T { self[1] }\n}\nfn main() {}\n");
    assert_contains(&out, "impl blocks are only allowed for structs and enums defined in the same package");
}

#[test]
fn methods_that_change_a_view_need_something_that_can_change() {
    let out = errors(
        "fn sorted(v: &Vec<i32>) { v.sort(); }\n\
         fn main() {\n    \
             let v = vec_of();\n    \
             v.reverse();\n    \
             let a = [3, 1, 2];\n    \
             a.sort();\n    \
             let r = &a;\n    \
             r.fill(0);\n    \
             let view = a.as_slice();\n    \
             view.swap(0, 1);\n\
         }\n\
         fn vec_of() -> Vec<i32> { Vec::new() }\n",
    );
    assert_contains(&out, ":1: Error: `sort` changes the elements, which cannot be done through a `&` reference");
    assert_contains(&out, ":4: Error: cannot borrow as mutable `v`: it is not declared `mut`");
    assert_contains(&out, ":6: Error: cannot borrow as mutable `a`: it is not declared `mut`");
    assert_contains(&out, ":8: Error: `fill` changes the elements, which cannot be done through a `&` reference");
    assert_contains(&out, ":10: Error: no method `swap` found for type `[i32]`; `swap` changes the elements, which needs a `[mut T]` view");
}

#[test]
fn a_vec_method_asked_of_an_iterator_says_how_to_keep_the_items() {
    let out = errors("fn main() {\n    let n = \"a,b\".split(',').len();\n    let w = \"a b\".split_whitespace();\n    let first = w.first();\n}\n");
    assert_contains(&out, ":2: Error: no method `len` found for type `Split<char>`; it is an iterator: `.count()`, or `.collect::<Vec<_>>()` keeps its items");
    assert_contains(&out, ":4: Error: no method `first` found for type `SplitWhitespace`; it is an iterator: `.collect::<Vec<_>>()` keeps its items");
}
