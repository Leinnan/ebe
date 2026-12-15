# Structs, enums, tuples and closures

This chapter covers the types you declare and the values you build from them: structs,
enums, `match` and patterns, the attributes that items can carry, tuples, and closures.

## Structs, enums and `match`

```ebe
#[copy]
struct Point { x: f64, y: f64 }

enum Shape {
    Circle(f64),
    Rect { w: f64, h: f64 },
    Empty,
}

impl Shape {
    pub fn area(&self) -> f64 {
        match self {
            Shape::Circle(r) => 3.14159 * *r * *r,
            Shape::Rect { w, h } => *w * *h,
            Shape::Empty => 0.0,
        }
    }
}
```

* A struct without fields can be declared as `struct Marker;`. Its name is then also its
  only value and a pattern: `let m = Marker;`.
* Methods are declared in `impl` blocks. A method takes `self`, `&self` or `&mut self` as
  its first parameter. A method that changes the `self` it takes by value declares it as
  `mut self`, like any parameter that the function changes. A function in an `impl` block without a `self` parameter is called
  as `Type::name(..)`.
* An `impl` block must be in the same package as its type. A type from another package
  gets new methods through a trait (see [*Traits*](generics-and-traits.md#traits)).

### Struct update syntax: `..base`

A struct literal can end in `..base`. The fields that the literal does not name are then
taken from `base`, another value of the same struct:
`Tuning { speed: 2.0, ..Default::default() }`.

* The named fields are evaluated first, then `base`.
* When every field taken from `base` is a copy type, `base` is only read and stays usable.
* Otherwise the fields that own something move out of `base`, and `base` can no longer be
  used. The values that `base` holds for the named fields are dropped.
* Nothing may follow `..base`.
* When the struct has a destructor (a `drop` method), only copy fields can be taken from
  `base`.
* The private fields of a struct from another package cannot be taken.

### Enums with numbered variants

The variants of an enum without fields can be given numbers:
`enum Key { Enter = 13, Space = 32, Next }`. A variant without a number takes the number
after the one before it, so `Next` is 33.

* `variant as i32` returns the number of a variant.
* `E::from_number(n)` returns the variant with number `n` as an `Option`. It returns
  `None` for a number that no variant has.
* An enum that defines its own `from_number` keeps it.

```ebe
enum Level { Low = 1, Mid = 5, High = 9 }
assert_eq(Level::from_number(5), Some(Level::Mid));
assert_eq(Level::from_number(6), None);
```

### Patterns and `match`

A `match` must be exhaustive: its arms must cover every possible value. A pattern can be:

* a literal, a variable binding, or `_`, which matches anything;
* an enum variant, or a struct pattern such as `Point { x, .. }`;
* a range of integers or characters, such as `1..=9` or `'a'..'z'`;
* alternatives, such as `'+' | '-'`, which cannot bind variables.

A `match` on an integer or a `char` is exhaustive when its literals and ranges cover every
value, such as `0..=127` and `128..=255` for a `u8`. When they do not, the error names the
first value without an arm. Ranges inside another pattern (`Some(0..=255)`), floats and text
are not checked this way and need a `_` arm.

`if let` and `while let` match a single pattern.

`let pattern = value else { .. };` binds the pattern's variables for the rest of the block
when the value matches. When it does not match, the `else` block runs. That block must not
finish normally, so it ends in `return`, `break`, `continue` or a call such as `panic`:
`let Some(player) = game.player() else { return };`.

An arm can have a guard: `Shape::Circle(r) if *r > 10.0 => ..`. The arm is taken only
when the guard is `true`, so a guarded arm does not count toward exhaustiveness. A guarded
arm cannot move a value out of the matched value. Match on a reference instead.

Matching on a reference binds references (`r` in the first example is a `&f64`). Matching
on an owned value moves the bound parts out of it.

## Attributes

An attribute is written before an item, such as `#[copy]` before a struct. These are the
attributes that the compiler understands:

| Attribute | Goes on | Effect |
|---|---|---|
| `#[copy]` | Structs and enums | Values of the type are copied instead of moved. See [*Ownership*](ownership.md#ownership-moves-and-copies). |
| `#[reflect]` | Structs and enums | A program can inspect values of the type at run time. See [*Reflection*](reflection.md). |
| `#[keep_order]` | Structs | Marks the field order as deliberate, so the compiler and the tools suggest no other. See [*Memory layout*](memory-layout.md#padding-the-compiler-warns-about). |
| `#[must_use]` | Functions, structs and enums | Warns when a result or a value of the type is left unused. See [*Errors*](errors.md#values-that-must-be-used-must_use). |
| `#[deprecated]` | Functions, structs, enums, traits, type aliases, constants and statics | Warns at every use. See [below](#deprecated). |
| `#[inline]`, `#[inline(never)]` | Functions | Asks for calls to be inlined, or never inlined. See [below](#inline-and-optimize). |
| `#[optimize(..)]` | Functions | Builds one function with other optimization settings. See [below](#inline-and-optimize). |
| `#[cold]` | Functions | Marks a function as rarely called. LLVM release builds treat a branch that calls it as unlikely. |
| `#[test]` | Functions | Marks a test. See [*Tests*](tests-and-docs.md#tests). |
| `#[track_caller]` | Functions and methods of `impl Type` blocks | A panic in the function reports the caller's line. See [*Errors*](errors.md#reporting-the-callers-line-track_caller). |
| `#[thread_local]` | Statics | Every thread has a separate value. See [*Statics*](basics.md#thread-local-statics). |
| `#[link(name = "..")]` | `extern` blocks | Links a C library. See [*Calling C*](calling-c.md). |
| `#[link_name("..")]` | Functions in `extern` blocks | Sets the C name of the function. See [*Calling C*](calling-c.md). |
| `#[export]` | Functions | C can call the function by name. See [*Calling C*](calling-c.md#exporting-a-function-by-name). |
| `#[cfg(..)]` | Any item, field or variant, and statements, match arms and struct-literal fields | Compiles the code only on some systems or with some features. See [*Calling C*](calling-c.md). |

Any other attribute is an error ("unknown attribute"), with one exception. A `#[reflect]`
type, its fields and its variants can carry attributes that the compiler gives no meaning
to, and a program reads them through reflection (see
[*Custom attributes*](reflection.md#custom-attributes)).

### Deprecated

`#[deprecated]` or `#[deprecated("use `area` instead")]` marks an item as deprecated.

* Every use of the item in a function body or in the value of a static gets a warning.
  Uses inside other deprecated items and in the methods of a deprecated type do not.
* Editors show the use struck through, and the documentation marks the item.
* Uses that appear only in a signature, such as the type of a parameter or a field, are not
  reported yet.

### Inline and optimize

`#[inline]` on a function hints that calls to it are worth inlining, which means replacing
each call with the function's body. `#[inline(never)]` keeps them as calls. Only LLVM
release builds act on these hints. Cranelift, the backend of development builds, does not
inline, and accepts both attributes without effect.

`#[optimize(speed)]`, `#[optimize(size)]` and `#[optimize(none)]` build one function with
that setting, whatever the profile sets for its package (see
[*Profiles*](../packages-and-native/dependencies.md#profiles-profile)). Use it to optimize a hot loop
in a development build, or to leave a function unoptimized in a release build so you can
follow it in a debugger.

* Closures written in the function are built the same way.
* `none` also means that the function is never inlined, so `#[optimize(none)]` cannot be
  combined with `#[inline]`.

## Tuples

A tuple groups a few values without declaring a struct for them:

```ebe
fn div_rem(a: i32, b: i32) -> (i32, i32) {
    (a / b, a % b)
}

let (quotient, remainder) = div_rem(17, 5);
let pair = div_rem(9, 2);
println("{} {} {}", pair.0, pair.1, pair);      // 4 1 (4, 1)
```

* Elements are read and assigned with `.0`, `.1` and so on.
* A pattern takes a tuple apart in `let`, `match` and `for`:
  `for (name, count) in &totals { .. }`.
* A tuple is a copy type when all its elements are. It compares, orders, hashes and prints
  like any other value.
* A tuple has two to eight elements.

## Closures

A closure is a function written where it is used. It can use the variables around it:

```ebe
let limit = 20;
let pricey = items.iter().filter(|item| item.price > limit).count();
items.sort_by(|a, b| a.price.cmp(&b.price));

let add = |a: i32, b: i32| a + b;
let describe = |n: i32| -> str {
    if n < 0 { return "negative"; }
    "not negative"
};
```

* Parameter types can be left out when the closure is passed to a function, or assigned to
  a variable whose type states them.
* A closure with a written result type needs a block as its body.
* `return` and `?` inside a closure return from the closure.
* The type of a closure is written `|A, B| -> R`:
  `fn apply(f: |i32| -> i32, x: i32) -> i32`.
* A named function or an enum variant can be passed where a closure is expected:
  `numbers.iter().map(double)`, `result.map_err(AppError::Io)`.
* A function pointer, `fn(A) -> R`, is a different and smaller type. It is the type that C
  understands.

### Capturing variables

**A closure captures by value.** When the closure is created, the variables it uses are
copied into it, or moved into it when they are not copy types. A variable that was moved
into a closure can no longer be used outside it. The closure owns what it captured, and
drops it when the closure itself is dropped. A closure can be called any number of times.

Because the closure holds its own copies, assigning to a captured variable inside the
closure changes the closure's copy and not the variable outside. To share a variable,
capture a reference to it. As with every reference in Ebe, you must keep the variable
valid while the closure uses it:

```ebe
let mut total = 0;
let slot = &mut total;
let add = |n: i32| { *slot += n; };
add(5);
```

* A closure is moved, not copied, and cannot be cloned.
* A closure can be stored in a struct field or a `Vec`, and returned from a function. A
  closure stored in a field is called as `(button.on_click)(x)`.
* A closure written inside another closure cannot capture a variable that is not a copy
  type from the function around both.
