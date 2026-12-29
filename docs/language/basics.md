# Types, variables and control flow

This chapter covers the building blocks of an Ebe function: the built-in types, variables,
functions and `main`, constants, loops, statics, arrays and slices, and files built into
the program with `include_str` and `include_bytes`.

## Types

| Type | Notes |
|---|---|
| `i8 i16 i32 i64 isize`, `u8 u16 u32 u64 usize` | Integers. Arithmetic wraps on overflow, unless the profile has [overflow checks](../packages-and-native/dependencies.md#overflow-checks). A literal without a suffix is an `i32`. |
| `f32 f64` | Floats. A float literal without a suffix is an `f64`. |
| `bool`, `char` | `char` is a Unicode scalar value. |
| `str` | UTF-8 text stored elsewhere, as a pointer and a length. Copied by value. String literals are `str`. |
| `[T]`, `[mut T]` | Slice: consecutive `T`s stored elsewhere, as a pointer and a length. Copied by value. Only a `[mut T]` can be written through. See [*`for` loops, indexing and slices*](#for-loops-indexing-and-slices). |
| `[T; N]` | Array of fixed size `N`: `[1, 2, 3]`, or `[0; 16]` for 16 zeros (the repeated value must be a copy type). |
| `&T`, `&mut T` | References. Never null. Ebe has no lifetimes. See [*References*](ownership.md#references-and-raw-pointers). |
| `*T` | Raw pointer, which may be null. Using one requires `unchecked`. |
| `fn(A, B) -> R` | Function pointer. |
| `\|A, B\| -> R` | Closure: a function together with the variables it captured. See [*Closures*](structs-enums-closures.md#closures). |
| `(A, B)` | Tuple of two to eight values. See [*Tuples*](structs-enums-closures.md#tuples). |
| `()` | Unit, the type of an expression with no value. `!` is the type of expressions that never return. |
| structs, enums | Types you declare. They can be generic over types: `struct Pair<A, B> { .. }`. |

### Type aliases

`type Name = Type;` declares a type alias, a second name for an existing type. The alias
can be used wherever the original type can. It is not a new type, so values of the alias
and of the original type are interchangeable. An alias can take type parameters, and it can
be `pub` and imported like a type:

```ebe
pub type Meters = f32;
pub type ByName<V> = Map<String, V>;
type Row = [u8; WIDTH];

let mut heights: ByName<Meters> = Map::new();
let origin = Here { x: 0, y: 0 };   // with `type Here = Point;`, values are made, matched
let zero = Here::ZERO;              // and named through `Here` as through `Point`
```

An alias cannot refer to itself, even through another alias. Its type parameters cannot
have bounds.

### Conversions and limits

Ebe converts a value to another type only when you write `as`. `as` converts:

* between number types;
* from `bool` or `char` to an integer, and from `u8` to `char`;
* between pointers and integers, and from a reference to a raw pointer;
* from an enum without fields to an integer.

Every number type has its limits as constants: `i32::MAX`, `u8::MIN`, `f64::MAX`,
`f64::EPSILON`, `f64::INFINITY`, `f64::NAN`.

### Escapes in literals

String and character literals accept the escapes `\n`, `\r`, `\t`, `\0`, `\\`, `\"`, `\'`
and `\xHH`. Any other escape is an error. `\x80` to `\xff` are not characters, so they are
accepted only in C string literals (`c"..."`, see [*Calling C*](calling-c.md)), where each
one stands for a single byte.

### Built-in methods

`str` has `len()`, `bytes()` (its bytes as a `[u8]`) and `ptr()`. `[T]` has `len()` and
`ptr()`. Arrays have `len()` and `as_slice()`. The core library adds the everyday methods of
`str` and `char` (see [*The core library*](core-library.md)).

A type that implements `AsStr`, such as `String`, has the methods of `str` too, so
`name.trim().starts_with("a")` works on a `String` (see
[*The traits the language knows*](generics-and-traits.md#the-traits-the-language-knows)).

## Variables, functions, control flow

```ebe
const LIMIT: i32 = 10;
const BUFFER: usize = 4 * 1024;        // literals, other constants and operators

fn clamp(value: i32, low: i32, high: i32) -> i32 {
    if value < low { low } else if value > high { high } else { value }
}

fn main() {
    let x = 5;                         // immutable
    let mut total = 0;                 // mutable
    for i in 0..LIMIT { total += clamp(i, 2, x); }
    let mut n = total;
    while n > 0 { n = n / 2; }
    loop { break; }
    println("{}", total);
}
```

* `let` declares a variable that cannot be changed. `let mut` declares one that can.
* The compiler infers the types of local variables. Function signatures always state the
  types of the parameters and the result.
* In a function body, `_` stands for a type that the compiler works out:
  `let v: Vec<_> = Vec::new();`.
* Blocks are expressions. The last expression in a block, written without a `;`, is the
  value of the block. `if`, `match` and blocks can be used wherever a value is expected.
* The compound assignment operators are `+= -= *= /= %= &= |= ^= <<= >>=`.

### Functions and `main`

The program starts at `main`. `main` takes no parameters, or one parameter that holds the
command-line arguments, with the program's name first:

```ebe
fn main(args: Vec<String>) {
    for arg in &args { println("{}", arg); }
}
```

`main` returns nothing, a `Result`, or an exit status. The four return types and the exit
status each one produces are listed in
[*Returning an error from `main`*](errors.md#returning-an-error-from-main).

### Output buffering

`print` and `println` do not pass every call to the operating system. They collect the
output in a buffer and write it out a line at a time when standard output is a terminal.
When standard output is a file or a pipe, they write it in blocks of 8 KiB, which is many
times faster for a program that prints a lot.

The buffer is written out:

* when the program ends, also when it ends through `process::exit(code)`;
* before the program writes to standard error;
* before a panic message;
* before the program reads standard input, so a prompt printed without a newline appears.

`io::stdout()` writes through the same buffer. When two threads print lines at the same
time, the lines do not mix. A program that a signal ends (see
[*Signals*](core-library.md#signals)) loses the output still in the buffer, as a C program
does.

`print` and `println` return nothing, so a write that fails does not stop the program. A
write fails when standard output is closed, when the disk behind a redirect is full, or
when the program that reads the pipe has ended and `SIGPIPE` is ignored. Ebe remembers the
failure:

* `core::stdout_failed()` returns `true` from then on. A loop that prints a lot can check it
  now and then.
* `io::stdout().flush()` returns an error from then on.
* A program that would end with status 0 ends with status 1, and prints
  `ebe: could not write to standard output` on standard error.

## Constants

A constant holds a number, a `bool`, a `char` or a `str`. Its value is a constant
expression made of literals, other constants (declared in any order), arithmetic, bitwise
operators, comparisons, short-circuit `&&` and `||`, `if` expressions, `as` casts, field
access, indexing, `size_of`, and `align_of`. An array length is a constant expression too:
`[u8; BUFFER]`, `[0; SLOTS * 2]`. Scalar constants can also be declared inside a function
body and used as range pattern endpoints (`0..=LIMIT`).

A constant can also be a struct, an enum, a tuple, an array or an immutable slice (`[T]`)
made of such values. Nothing in it may have a destructor or point to mutable memory, so it
cannot hold a `String`, a `Vec`, a reference or a raw pointer (a `str` is allowed). The
compiler writes the constant into the program as read-only data. Indexing a constant reads
the element in place, and every other use of the constant makes a separate copy of its
value.

```ebe
const ORIGIN: Point = Point { x: 0, y: 0 };
const MOVED: Point = Point { x: 10, ..ORIGIN };
const POWERS: [u32; 4] = [1, 10, 100, 1000];
const SLICE: [i32] = [1, 2, 3];
const DEFAULT_COLOR: Option<Rgb> = Some(Rgb { r: 255, g: 0, b: 0 });
let mut p = ORIGIN;          // a copy
let thousand = POWERS[3];    // read in place
```

The impl block of a struct or an enum can hold constants too, including generic impl blocks.
They are named like the type's functions:

```ebe
impl Point {
    pub const ZERO: Point = Point { x: 0, y: 0 };
    pub const UNIT_X: Self = Self { x: 1, y: 0 };
    pub const DIMENSIONS: usize = 2;
}
let coords: [i32; Point::DIMENSIONS] = [Point::UNIT_X.x, Point::ZERO.y];
```

Inside the impl, a constant can also be named `Self::NAME`. A trait can also declare
constants, which each impl gives a value: see [Constants in
traits](generics-and-traits.md#constants-in-traits).

### Compile-time functions, `const` blocks and `const_assert`

A function marked `const fn` can run during compilation (compile-time function evaluation).
It may use local variables, mutation, loops, `if`, `match`, structs, enums and arrays, and
it may call other `const fn` functions. It cannot call non-const functions or read `static`
items. The float methods and the functions of `core::math` are `const fn`, so constants can
use `sqrt`, `sin` and the other math functions; `core::math3d` rotations and transforms can
be constants too. The compiler evaluates these calls itself rather than calling the build
machine's math library, so their values do not depend on that machine. See the rounding
rules under [the core library](core-library.md#numbers).

A result that does not fit its type is an error in all that the compiler evaluates:
constants, `const` blocks and the `const fn` functions that they call. The `wrapping_` and
`overflowing_` methods of the integer types wrap there too.

A `const { ... }` block evaluates its body during compilation and embeds the result as
read-only data. A `const` block cannot read runtime variables from the enclosing function,
but it can use type parameters of a generic function.

`const_assert(condition)` and `const_assert(condition, "message")` check a boolean
condition during compilation and fail the build if it is `false`.

```ebe
const fn fact(n: i32) -> i32 {
    let mut acc = 1;
    let mut i = 2;
    while i <= n {
        acc = acc * i;
        i = i + 1;
    }
    acc
}

const FACT5: i32 = fact(5);

fn double_size<T>() -> usize {
    const_assert(size_of::<T>() >= 4, "type is too small");
    const { size_of::<T>() * 2 }
}
```

## Loops

Ebe has three loops:

* `while condition { .. }` runs while the condition is `true`.
* `loop { .. }` runs until a `break`.
* `for` runs once for each element of a range, a collection or an iterator (see
  [*`for` loops, indexing and slices*](#for-loops-indexing-and-slices)).

`while let pattern = value { .. }` runs as long as the value matches the pattern.

A loop can have a label, written `'name:` before the loop. `break 'name` leaves the
labeled loop, and `continue 'name` starts its next iteration, even from inside an inner
loop.

A `loop` is an expression. `break value` leaves the loop and makes `value` the result of
the loop. Every `break` in that loop must then give a value of the same type.

```ebe
'rows: for r in 0..rows {
    for c in 0..cols {
        if grid[r][c] == wanted {
            break 'rows;
        }
    }
}
let first_big = loop {
    n += 1;
    if n * n > 50 {
        break n;
    }
};
```

## Statics

A `static` is a value that lives as long as the program does and can be used from
anywhere:

```ebe
use core::sync::{Atomic, Mutex};

static REQUESTS: Atomic<u64> = Atomic::new(0);
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LIMIT: i32 = read_limit();                  // any expression: here a call

fn record(name: str) {
    REQUESTS.fetch_add(1);
    NAMES.lock().push(String::from(name));
}
```

* The value can be any expression of the static's type. **The static is initialized the
  first time it is used**, by the thread that uses it first. Other threads that use it in
  the meantime wait. A static that nothing uses is never initialized, and no code runs
  before `main`.
* **You cannot assign to a static** or take a `&mut` reference to it, because every part of
  the program, on every thread, may be using it. To change a static, give it a type that
  can change through a `&` reference: an `Atomic` for a number or a flag, and a `Mutex` for
  anything else.
* For the same reason, the type of a static must be `Sync`, which means that threads can
  share it (see [*Threads*](threads.md)). A `Vec<String>` is `Sync` and can be read from
  anywhere. A `Cell<i32>` and a struct with a raw pointer are not.
* A value cannot be moved out of a static. A static is never dropped, because there is no
  point at which nothing uses it any more.
* A static whose value depends on itself, directly or through other statics, panics when it
  is first used: `static A: i32 = B + 1; static B: i32 = A + 1;`.
* `pub static` makes the static visible to other packages. Every use of a static checks
  that its value is initialized, so a number that never changes is better declared as a
  `const`.

### Thread-local statics

A static marked `#[thread_local]` has **a separate value for every thread**. A thread's value is
initialized the first time that thread uses it, and dropped when the thread ends. Nothing
is shared, so the type does not need to be `Sync`. A `Cell` is the usual way to change the
value:

```ebe
use core::Cell;

#[thread_local]
static DEPTH: Cell<i32> = Cell::new(0);

fn enter() { DEPTH.set(DEPTH.get() + 1); }
```

The main thread's values of thread-local statics are not dropped when the program ends.

## `for` loops, indexing and slices

`for` iterates over integer ranges, arrays, slices (`[T]`) and any type that implements
`AsSlice`, such as `Vec`. The range `a..b` excludes `b`, and `a..=b` includes it.

* `for x in items` copies each element, so the element type must be a copy type (see
  [*Ownership*](ownership.md#ownership-moves-and-copies)).
* `for x in &items` and `for x in &mut items` yield references to the elements.
* `for` also runs any **iterator** to its end:
  `for (key, value) in scores.iter() { .. }` (see
  [*Iterators*](generics-and-traits.md#iterators)).

Indexing, `v[i]`, works on the same types. It is bounds-checked: an index past the end
panics.

Assigning to an element (`v[i] = x`), borrowing it mutably (`&mut v[i]`) and
`for x in &mut v` require `v` to be mutable. It must be a `let mut` variable or a value
reached through `&mut`.

A range in the brackets takes a part of the value instead of one element: `v[1..3]`,
`v[..n]`, `v[n..]`, `v[a..=b]`. The result is a slice `[T]` of those elements. Slicing a
`str` or a `String` returns a `str`, and the bounds count bytes. A range that does not fit
panics.

### Writing through a slice: `[mut T]`

A `[T]` is read-only. A `[mut T]` is a slice that can be written through, for functions
that change elements in place.

* `v.as_mut_slice()` returns a `[mut T]` of a mutable `Vec` or array.
* A part of a `[mut T]` is a `[mut T]`.
* A `[mut T]` can be passed where a `[T]` is expected.

```ebe
fn double_all(values: [mut i32]) {
    for v in &mut values { *v = *v * 2; }
}

double_all(numbers.as_mut_slice()[..2]);
```

### Slice methods

Slices have methods. A `Vec` and an array have the same methods, and so does any type that
implements `AsSlice` (and `AsMutSlice`, for the methods that change the elements):

```ebe
let (head, tail) = items.split_at(2);
if names.contains(&"ann") && path.starts_with(["usr"].as_slice()) { .. }
for pair in readings.windows(2) { println("{}", pair[1] - pair[0]); }
match sorted.binary_search(&key) { Ok(at) => .., Err(insert_at) => .. }

let mut v = vec_of_scores();
v.sort_by(|a, b| b.cmp(a));
v.as_mut_slice()[..3].fill(0);
```

* A method that changes the elements (`sort`, `reverse`, `swap`, `fill`, `iter_mut`)
  requires a `[mut T]`, a mutable array, or a `Vec` that can be borrowed mutably.
* `binary_search` returns `Ok(index)` of an equal element. When there is none, it returns
  `Err(index)` with the position where the value would keep the order. The slice must be
  sorted.

## Files in the program: `include_str` and `include_bytes`

`include_str("path")` returns the contents of a file as a `str`, and `include_bytes("path")`
returns them as a `[u8]`. The compiler reads the file when it builds the program, and the
contents become part of the executable. The program needs no file next to it when it
runs:

```ebe
static ICON: [u8] = include_bytes("../assets/icon.png");
static HELP: str = include_str("help.txt");

fn main() {
    println("{}", HELP);
    println("the icon has {} bytes", ICON.len());
}
```

* The path is a string literal, **relative to the directory of the file that contains the
  call**. An absolute path is used unchanged.
* `include_str` requires a UTF-8 file. `include_bytes` accepts any file.
* The bytes of `include_bytes` start at a multiple of 16, so `core::bytes::view` can read
  numbers and vectors in them without a copy. See [plain data](memory-layout.md#plain-data).
* Editing an included file rebuilds the code that includes it, even though no source file
  changed.
* Both can be used wherever an expression can, except as the value of a `const`. Put an
  included file in a `static`, or call `include_str` or `include_bytes` where the value is
  used.
