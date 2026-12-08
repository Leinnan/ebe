# Calling C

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

Structs can cross by value too, exactly as the platform's C compiler passes them, when the
struct is `#[copy]`, not generic and made only of such scalars, fixed-size arrays of them, or
other structs of that kind. Its fields are laid out like the C struct with the same fields in
the same order:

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

A named Ebe function can be handed to C wherever C expects a function pointer. Its type is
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

A function C calls can take and return numbers, `bool`, pointers, references and the
`#[copy]` structs an extern function can pass, and the compiler checks this for every `fn`
type in an extern signature and for the `fn` fields of a struct whose address is passed.
Callbacks that pass structs by value are common in C libraries (a ray-cast callback that is
handed the hit point and normal, a debug-draw table):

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

A function pointer whose type takes or returns such a struct is called the C way wherever it
is called, from C or from Ebe: taking the address of an Ebe function of that type gives a
small entry that receives the arguments as C passes them, and an Ebe call through the pointer
passes them as C does. So the same pointer can refer to an Ebe function or to a C function
(the address of an extern function, or one C hands back). Closures and the methods of `dyn`
values are not affected.

### Exporting a function by name

`#[export]` gives a function a name C can find it by, the function's own or the one given:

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

An exported function is free-standing (not a method), not generic, and takes and returns
numbers, `bool`, pointers and references (not structs by value: C calls it by its name, the
Ebe way). Its name is its symbol, so it is the program's or library's
for C code linked in, for the system's loader (`dlsym`, `core::dylib`), and for plugins:
two exports of one name do not link. A project with a `[lib]` table makes a shared library
of them (see [*Shared libraries*](../packages-and-native.md#shared-libraries-lib)).

A closure is not a function pointer: it carries its captured variables with it. C libraries
make room for that with a `void *data` argument they pass back to the callback. Move the
closure to the heap, pass its address as the data, and register a named function that calls
it:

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

The closure lives until it is read back out and its room released: `boxed.read();
dealloc(boxed);`. Do that only once C can no longer call it.

C differs between systems. An item marked `#[cfg(os = "macos")]`, `#[cfg(os = "linux")]`,
`#[cfg(os = "windows")]`, `#[cfg(os = "ios")]` or `#[cfg(os = "android")]` exists only when
the program is built for that system; `#[cfg(family = "unix")]` (or `#[cfg(unix)]`) covers
all of them but Windows, and `#[cfg(family = "windows")]` (or `#[cfg(windows)]`) Windows.
Two more words name what systems share underneath: `#[cfg(apple)]` is macOS and iOS (one
kernel, one C library, Foundation), and `#[cfg(linux_like)]` is Linux, Android and the
browser (the Linux kernel's interfaces); `os = "macos"` and `os = "linux"` are false on a
phone (see [*Building for iPhone and Android*](../mobile.md)). `arch = "aarch64"` or
`arch = "x86_64"` narrows an item to a processor, so two declarations of the same name can
stand side by side. Questions side by side must all hold; `not(..)`, `any(..)` and `all(..)`
combine them otherwise, as in `#[cfg(any(os = "linux", os = "windows"))]`, and
`feature = ".."` asks about a feature of the package's `ebe.toml` (see
[*Features*](../packages-and-native.md#features-features)). `#[cfg]` goes on items, the items
of an `impl` or a trait, `use` declarations, struct fields and enum variants. A program built for the browser
(`ebe build --target wasm32-emscripten`) is `os = "linux"`, `family = "unix"`, since
Emscripten's C library is musl's, and `arch = "wasm32"`, which is how code tells it apart:

```ebe
#[cfg(os = "macos")]
const CLOCK_MONOTONIC: i32 = 6;

#[cfg(os = "linux")]
const CLOCK_MONOTONIC: i32 = 1;
```

In WebAssembly a pointer and a `usize` take four bytes, as `size_t` does, and C's `long` too:
declare a C `long` as `isize`, not `i64`, where the browser matters.

A C function that takes more arguments than it names, such as `printf` or `fcntl`, is
declared with `...` after its named parameters. The extra arguments are integers of 32 bits
or more and pointers, passed as C passes them; a smaller integer is converted with `as i32`
first, as C would do it:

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

Not supported: floating-point extra arguments, enums, `str`, slices and bare arrays in extern
signatures, and `#[export]` functions that take or return structs (pass a pointer instead).
Struct passing is implemented for arm64 (macOS, Linux), x86-64 (macOS, Linux, Windows) and,
with the LLVM backend, WebAssembly.
