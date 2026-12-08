# Types, variables and control flow

## Types

| Type | Notes |
|---|---|
| `i8 i16 i32 i64 isize`, `u8 u16 u32 u64 usize` | Arithmetic wraps on overflow. Unsuffixed literals default to `i32`. |
| `f32 f64` | Unsuffixed literals default to `f64`. |
| `bool`, `char` | `char` is a Unicode scalar value. |
| `str` | Borrowed UTF-8 view (pointer + length), copied by value. String literals are `str`. |
| `[T]`, `[mut T]` | Borrowed view of consecutive `T`s (pointer + length), copied by value. Only a `[mut T]` can be written through. |
| `[T; N]` | Fixed-size array. `[1, 2, 3]`, `[0; 16]` (the repeated value must be copy). |
| `&T`, `&mut T` | References. Never null. No lifetimes; see [*References*](ownership.md#references-and-raw-pointers). |
| `*T` | Raw pointer, may be null. Use requires `unchecked`. |
| `fn(A, B) -> R` | Function pointer. |
| `\|A, B\| -> R` | Closure: a function together with the variables it captured. See [*Closures*](structs-enums-closures.md#closures). |
| `(A, B)` | Tuple of two to eight values. See [*Tuples*](structs-enums-closures.md#tuples). |
| `()` | Unit. `!` is the type of expressions that never return. |
| structs, enums | User-defined. Generic over types: `struct Pair<A, B> { .. }`. |

`type` gives a type another name, which stands for it wherever it is written. It is not a
type of its own: values of the two mix freely. An alias can take type parameters, and can
be `pub` and imported like a type:

```ebe
pub type Meters = f32;
pub type ByName<V> = Map<String, V>;
type Row = [u8; WIDTH];

let mut heights: ByName<Meters> = Map::new();
let origin = Here { x: 0, y: 0 };   // `type Here = Point;`: values are made, matched
let zero = Here::ZERO;              // and named through it as through `Point`
```

An alias cannot name itself, even through another alias, and its type parameters take no
bounds.

Conversions are explicit with `as` (between numbers, `bool`/`char` to integers, `u8` to
`char`, pointers and integers, references to raw pointers, an enum without fields to an
integer).

Every number type has its limits as constants: `i32::MAX`, `u8::MIN`, `f64::MAX`,
`f64::EPSILON`, `f64::INFINITY`, `f64::NAN`.

String and character literals understand the escapes `\n`, `\r`, `\t`, `\0`, `\\`, `\"`, `\'`
and `\xHH`; anything else is an error. `\x80` to `\xff` are not characters and are only
accepted in `c"..."` literals, where they stand for that one byte.

Useful built-in methods: `s.len()`, `s.bytes()` (a `[u8]`) and `s.ptr()` on `str`;
`.len()` and `.ptr()` on `[T]`; `.len()` and `.as_slice()` on arrays. The core library adds
the everyday methods of `str` and `char` (see [*The core library*](core-library.md)). A type that implements
`AsStr`, such as `String`, has the methods of `str` too: `name.trim().starts_with("a")`
works on a `String` (see [*The traits the language knows*](generics-and-traits.md#the-traits-the-language-knows)).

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

`main` takes no parameters, or the command-line arguments (the program's name first):

```ebe
fn main(args: Vec<String>) {
    for arg in &args { println("{}", arg); }
}
```

`main` returns nothing, a `Result<(), E>` (see [*Errors*](errors.md)), or the status the program ends
with: a `core::process::ExitCode`, or a `Result<ExitCode, E>`.

```ebe
use core::process::ExitCode;

fn main(args: Vec<String>) -> ExitCode {
    if args.len() < 2 {
        eprintln("usage: greet NAME");
        return ExitCode::new(2);
    }
    println("hello, {}", args[1]);
    ExitCode::success()
}
```

`print` and `println` gather what they write and hand it to the system a line at a time
when standard output is a terminal, and in pieces of 8 KB when it is a file or a pipe,
which is many times faster for a program that prints a lot. What is gathered is written
out when the program ends, also through `process::exit(code)`, before standard error is
written to, before a panic message, and before standard input is read, so a prompt printed
without a newline shows. `io::stdout()` writes through the same buffer. Lines that two
threads print at once do not run into each other. A program that a signal ends (see
[*Signals*](core-library.md#signals)) loses what was gathered and not yet written, as a C program does.

Blocks are expressions; the last expression without `;` is the value. `if`, `match` and
blocks can be used wherever a value is expected. Types of locals are inferred;
function signatures are always written out. In a body, `_` stands for a type to be worked
out: `let v: Vec<_> = Vec::new();`.

Constants hold numbers, `bool`, `char` or `str`. Their value is a constant expression:
literals, other constants (in any order), arithmetic, comparisons and `as` casts. An array
length is a constant expression too: `[u8; BUFFER]`, `[0; SLOTS * 2]`.

A constant can also be a struct, an enum, a tuple or an array made of such values, as long
as nothing in it cleans up after itself or points elsewhere (no `String`, `Vec`, reference or
raw pointer; `str` is fine). It is written into the program as read-only data: indexing it
reads it where it is, and each use of its value is a copy of its own.

```ebe
const ORIGIN: Point = Point { x: 0, y: 0 };
const POWERS: [u32; 4] = [1, 10, 100, 1000];
const DEFAULT_COLOR: Option<Rgb> = Some(Rgb { r: 255, g: 0, b: 0 });
let mut p = ORIGIN;          // a copy
let thousand = POWERS[3];    // read in place
```

The impl of a struct or an enum can hold constants too, named like its functions:

```ebe
impl Point {
    pub const ZERO: Point = Point { x: 0, y: 0 };
    pub const UNIT_X: Self = Self { x: 1, y: 0 };
    pub const DIMENSIONS: usize = 2;
}
let coords: [i32; Point::DIMENSIONS] = [Point::UNIT_X.x, Point::ZERO.y];
```

Inside the impl they are also `Self::NAME`. The impl must be for one type, without type
parameters, and traits do not have constants yet.

`while let pattern = value { .. }` loops as long as the pattern matches. The compound
assignments are `+= -= *= /= %= &= |= ^= <<= >>=`.

A loop can have a label, which `break` and `continue` name to leave or go on with a loop
around the innermost one. A `loop` is an expression: `break value` leaves it with a value,
and every `break` out of it gives one of the same type.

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

### Statics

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

* The value is any expression of the static's type. It is **made the first time the static
  is used**, by whichever thread gets there first; other threads that use it meanwhile wait.
  A static nothing uses is never made, and a program does nothing before `main`.
* **A static is not assigned to**, and no `&mut` of it can be taken: every part of the
  program, on every thread, may be using it. What has to change is given a type that
  changes through `&`: an `Atomic` for a number or a flag, a `Mutex` for anything else.
* For the same reason its type has to be `Sync` (see [*Threads*](threads.md)). A `Vec<String>` is, and can
  be read from everywhere; a `Cell<i32>` or a struct with a raw pointer is not.
* A value cannot be moved out of a static, and a static is never dropped: there is no point
  at which nothing uses it any more.
* A static whose value is made from the static itself, directly or through others, is a
  panic when it is first used: `static A: i32 = B + 1; static B: i32 = A + 1;`.
* `pub static` makes it visible to other packages. Every use costs a check that the value
  is there, so a number that never changes is better a `const`.

`#[thread_local] static` gives **every thread a value of its own**, made the first time
that thread uses it and dropped when the thread ends. Nothing is shared, so the type need
not be `Sync`, and a `Cell` is the usual way to change it:

```ebe
use core::Cell;

#[thread_local]
static DEPTH: Cell<i32> = Cell::new(0);

fn enter() { DEPTH.set(DEPTH.get() + 1); }
```

The main thread's values of thread-local statics are not dropped when the program ends.

`for` iterates integer ranges (`a..b`, `a..=b`), arrays, `[T]` views and any type that
implements `AsSlice`, such as `Vec`. `for x in items` copies each element and so
needs a `#[copy]` element type; `for x in &items` and `for x in &mut items` yield references.
Indexing (`v[i]`) works on the same types and is bounds-checked.

`for` also runs any **iterator** to its end: `for (key, value) in scores.iter() { .. }`
(see [*Iterators*](generics-and-traits.md#iterators)).

Assigning to an element (`v[i] = x`), borrowing it mutably (`&mut v[i]`) and `for x in &mut v`
need `v` to be mutable: a `let mut` variable, or a value reached through `&mut`.

A range in the brackets takes a part instead of an element: `v[1..3]`, `v[..n]`, `v[n..]`,
`v[a..=b]`. The result is a `[T]` view of those elements, or a `str` when a `str` or `String`
is sliced (the bounds count bytes). A range that does not fit panics.

A `[T]` is read-only. A `[mut T]` is a view that can be written through, for functions that
change elements in place. `v.as_mut_slice()` makes one from a mutable `Vec` or array, a part
of a `[mut T]` is a `[mut T]`, and a `[mut T]` can be passed where a `[T]` is expected:

```ebe
fn double_all(values: [mut i32]) {
    for v in &mut values { *v = *v * 2; }
}

double_all(numbers.as_mut_slice()[..2]);
```

Views have methods, and a `Vec` and an array have them too, as does any type that implements
`AsSlice` (and `AsMutSlice`, for the methods that change the elements):

```ebe
let (head, tail) = items.split_at(2);
if names.contains(&"ann") && path.starts_with(["usr"].as_slice()) { .. }
for pair in readings.windows(2) { println("{}", pair[1] - pair[0]); }
match sorted.binary_search(&key) { Ok(at) => .., Err(insert_at) => .. }

let mut v = vec_of_scores();
v.sort_by(|a, b| b.cmp(a));
v.as_mut_slice()[..3].fill(0);
```

* A method that changes the elements (`sort`, `reverse`, `swap`, `fill`, `iter_mut`) needs a
  `[mut T]`, a mutable array, or a `Vec` that can be borrowed mutably.
* `binary_search` gives `Ok(index)` of an equal element, or `Err(index)` where the value
  would go to keep the order; the view has to be sorted.

### Files in the program: `include_str` and `include_bytes`

`include_str("path")` is the contents of a file as a `str`, and `include_bytes("path")` as a
`[u8]`. The file is read when the program is built and its contents become part of the
executable, so the program needs no file next to it when it runs:

```ebe
static ICON: [u8] = include_bytes("../assets/icon.png");
static HELP: str = include_str("help.txt");

fn main() {
    println("{}", HELP);
    println("the icon has {} bytes", ICON.len());
}
```

* The path is a string literal, **relative to the directory of the file the call is in**
  (an absolute path is taken as it is). `include_str` needs a UTF-8 file; `include_bytes`
  takes any.
* Editing an included file rebuilds what includes it, with no change to the source file.
* They can be written wherever an expression can, but not as the value of a `const`: put
  an included file in a `static`, or call it where the value is used.
