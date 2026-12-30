# Calling C

This chapter covers calling C functions from Ebe and Ebe functions from C: `extern "C"`
blocks, structs passed by value, callbacks, exported functions, closures as callbacks,
conditional compilation with `#[cfg]`, and variadic functions.

## Declaring C functions

An `extern "C"` block declares functions that C code defines. `#[link(name = "m")]` links
the C library `libm`. `#[link_name("cos")]` sets the C name of a function whose Ebe name
differs. Extern functions are unchecked, so they can be called only inside an
`unchecked` block:

```ebe
#[link(name = "m")]
extern "C" {
    fn puts(s: *u8) -> i32;
    #[link_name("cos")]
    fn c_cos(x: f64) -> f64;
}

fn main() {
    unchecked { puts(c"hello from C"); }      // c"..." is a NUL-terminated *u8
}
```

Extern functions may take and return numbers, `bool`, pointers and references.

### Structs by value

A struct can be passed by value too, exactly as the platform's C compiler passes it. The
struct must be `#[copy]` and not generic. Its fields must be scalars of the kinds above,
fixed-size arrays of them, or other structs of this kind. The fields are laid out like
those of a C struct with the same fields in the same order:

```ebe
#[copy]
struct DivResult { quot: i32, rem: i32 }

extern "C" {
    fn div(numer: i32, denom: i32) -> DivResult;   // div_t div(int, int) from <stdlib.h>
}

fn main() {
    let r = unchecked { div(17, 5) };
    println("{} remainder {}", r.quot, r.rem);     // 3 remainder 2
}
```

## C calling Ebe

A named Ebe function can be passed to C wherever C expects a function pointer. Its type is
written `fn(A, B) -> R` in the `extern` declaration:

```ebe
extern "C" {
    fn qsort(base: *i32, count: usize, size: usize, compare: fn(*i32, *i32) -> i32);
}

fn descending(a: *i32, b: *i32) -> i32 {
    unchecked { *b - *a }
}

fn main() {
    let mut numbers = [3, 9, 1, 7];
    let view = numbers.as_mut_slice();
    unchecked { qsort(view.ptr(), view.len(), size_of::<i32>(), descending); }
    println("{}", numbers);                        // [9, 7, 3, 1]
}
```

A function that C calls can take and return numbers, `bool`, pointers, references and the
`#[copy]` structs that an extern function can pass. The compiler checks this for every `fn`
type in an extern signature, and for the `fn` fields of a struct whose address is passed to
C. Callbacks that pass structs by value are common in C libraries, such as a ray-cast
callback that receives the hit point and normal, or a table of debug-draw functions:

```ebe
#[copy]
struct Vec3 { x: f32, y: f32, z: f32 }

extern "C" {
    // float cast(Vec3 from, Vec3 to, float (*hit)(Vec3 point, Vec3 normal, void *context), void *context)
    fn cast(from: Vec3, to: Vec3, hit: fn(Vec3, Vec3, *u8) -> f32, context: *u8) -> f32;
}

fn on_hit(point: Vec3, normal: Vec3, _context: *u8) -> f32 {
    println("hit at {} {} {}", point.x, point.y, point.z);
    1.0
}
```

A function pointer whose type takes or returns such a struct always uses the C calling
convention, whether C or Ebe calls it. Taking the address of an Ebe function of that type
produces a small entry function that receives the arguments as C passes them, and an Ebe
call through the pointer passes the arguments as C does. So the same pointer can refer to
an Ebe function or to a C function, such as the address of an extern function or a pointer
that C returned. Closures and the methods of `dyn` values are not affected.

### Exporting a function by name

`#[export]` makes a function visible to C under a symbol name. The name is the function's
own, or the one given as the argument:

```ebe
/// Adds two numbers, for C: `int math_add(int a, int b);`
#[export]
pub fn math_add(a: i32, b: i32) -> i32 {
    a + b
}

#[export("math_scale")]
pub fn scale(x: f64, by: f64) -> f64 {
    x * by
}
```

An exported function must be free-standing (not a method) and not generic. It takes and
returns numbers, `bool`, pointers and references. It cannot take or return structs by value,
because C calls it by its name with Ebe's calling convention for structs.

The name becomes the function's symbol in the program or library. C code linked into the
program, the system's loader (`dlsym`, `core::dylib`) and plugins all find the function by
that name. Two exports with the same name in one program are an error, and `ebe check`
reports it at both. A project with a `[lib]` table
builds a dynamic or static library that exports them (see
[Shared libraries](../packages-and-native/layout.md#shared-libraries-lib)).

### Initializing a hosted library

A library has no `main` function, so `core::library_init()` prepares the library runtime
without installing process-wide signal handlers or `atexit` callbacks. It switches
standard output to line buffering.

`core::set_log_hook(hook)` routes output from `print`, `eprint`, and unrecovered panics to
a host callback `fn(level: i32, text: str)`:

| Level | Source |
| --- | --- |
| `0` | Standard output |
| `1` | Standard error |
| `2` | Unrecovered panic message (also written to standard error) |

Call `core::clear_log_hook()` to remove the callback. See [shellcore](../shellcore.md) for
a bridge that calls `library_init` and forwards logs automatically.

## Closures as callbacks

A closure is not a function pointer, because it carries its captured variables with it. C
libraries make room for such data with a `void *data` argument that they pass back to the
callback. Move the closure to the heap, pass its address as the data, and register a named
function that calls it:

```ebe
use core::{alloc, dealloc};

extern "C" {
    fn on_event(f: fn(*u8, *u8), data: *u8);       // void on_event(void (*f)(void *sender, void *data), void *data)
}

fn call_closure(_sender: *u8, data: *u8) {
    unchecked { (*(data as *||))(); }              // calls the closure where it is
}

fn listen(f: ||) {
    unchecked {
        let boxed = alloc::<||>(1);
        boxed.write(f);
        on_event(call_closure, boxed as *u8);
    }
}
```

The closure stays alive until the program reads it back out and frees its memory, with
`boxed.read(); dealloc(boxed);`. Do that only after C can no longer call it.

## Conditional compilation with `#[cfg]`

C libraries differ between systems. An item marked `#[cfg(..)]` exists only when the
program is built for a target that matches the predicate. `#[cfg]` can go on items, on the
items of an `impl` or a trait, on `use` declarations, on struct fields and on enum
variants. Inside a function body it can go on a statement, a match arm and a field of a
struct literal (see [below](#cfg-inside-a-function-body)).

| Predicate | True when the program is built for |
|---|---|
| `os = "macos"` | macOS |
| `os = "linux"` | Linux, and the browser |
| `os = "windows"` | Windows |
| `os = "ios"` | iOS |
| `os = "android"` | Android |
| `family = "unix"`, or `unix` | every system except Windows |
| `family = "windows"`, or `windows` | Windows |
| `apple` | macOS and iOS, which share one kernel, one C library and Foundation |
| `linux_like` | Linux, Android and the browser, which share the Linux kernel's interfaces |
| `arch = "aarch64"` | arm64 processors |
| `arch = "x86_64"` | x86-64 processors |
| `arch = "wasm32"` | WebAssembly, in the browser |
| `threads` | every system, and the browser only in a build with [threads](../packages-and-native/shipping.md#threads-in-the-browser) |
| `feature = "name"` | a build with that feature of the package's `ebe.toml` turned on (see [Features](../packages-and-native/dependencies.md#features-features)) |

* `os = "macos"` and `os = "linux"` are false on a phone (see
  [Building for iPhone and Android](../mobile.md)).
* Several predicates in one `#[cfg]` must all hold. `not(..)`, `any(..)` and `all(..)`
  combine predicates in other ways, as in `#[cfg(any(os = "linux", os = "windows"))]`.
* A value that the compiler does not know, such as `os = "freebsd"`, is an error, and so is
  a feature that the package's `ebe.toml` does not declare. So a misspelling does not
  silently leave code out.
* Two declarations of the same name can stand side by side when their predicates select
  different targets:

  ```ebe
  #[cfg(os = "macos")]
  const CLOCK_MONOTONIC: i32 = 6;

  #[cfg(os = "linux")]
  const CLOCK_MONOTONIC: i32 = 1;
  ```

A program built for the browser (`ebe build --target wasm32-emscripten`) is
`os = "linux"` and `family = "unix"`, because Emscripten's C library is based on musl, a
Linux C library. Code tells the browser apart with `arch = "wasm32"`.

In WebAssembly, a pointer and a `usize` take four bytes, as `size_t` does, and so does C's
`long`. Where the browser matters, declare a C `long` as `isize`, not `i64`.

### `#[cfg]` inside a function body

Code that uses a conditional field or variant can be conditional too:

```ebe
struct Game {
    score: i32,
    #[cfg(os = "windows")]
    window: usize,
}

enum Event {
    Tick,
    #[cfg(os = "windows")]
    Resized(usize),
}

fn handle(event: Event) -> Game {
    let mut game = Game {
        score: 0,
        #[cfg(os = "windows")]
        window: 0,
    };
    match event {
        Event::Tick => game.score += 1,
        #[cfg(os = "windows")]
        Event::Resized(size) => game.window = size,
    }
    #[cfg(os = "windows")]
    println("window {}", game.window);
    game
}

fn main() {
    println("{}", handle(Event::Tick).score);
}
```

* The compiler does not check code that is left out, as with items.
* A statement that is left out declares nothing. A variable from a `let` under `#[cfg]`
  exists only for the statements under the same `#[cfg]`.
* The expression that is the value of a block cannot be conditional.
* `#[cfg]` is the only attribute allowed in these places.

## Variadic functions

A variadic C function, such as `printf` or `fcntl`, takes more arguments than it names.
Declare it with `...` after its named parameters. The extra arguments can be integers of
32 bits or more, floats and pointers, and they are passed as C passes them. An `f32` is
passed as a `double`, as in C. Convert a smaller integer with `as i32` first, which C does
on its own:

```ebe
extern "C" {
    fn snprintf(buffer: *u8, size: usize, format: *u8, ...) -> i32;
}

fn main() {
    let mut room: [u8; 32] = [0; 32];
    let n = unchecked { snprintf(room.as_mut_slice().ptr(), 32, c"%d of %lld", 3, 10i64) };
    println("{}", String::from_utf8_lossy(room.as_slice()[0..n as usize]));   // 3 of 10
}
```

## What is not supported

* Enums, `str`, slices and bare arrays in extern signatures.
* `#[export]` functions that take or return structs. Pass a pointer instead.

Passing structs by value is implemented for arm64 (macOS, Linux), for x86-64 (macOS, Linux,
Windows) and, with the LLVM backend, for WebAssembly.
