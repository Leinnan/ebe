# Errors, panics and assertions

This chapter covers how an Ebe program handles failure: the `Option` and `Result` types,
the `?` operator that passes an error up to the caller, and what `main` does with an
error. It also covers the `#[must_use]` warning, and the panics and assertions that stop
a program when it finds a bug.

## `Option` and `Result`

`Option` and `Result` are ordinary enums from `core` that the compiler knows about:

```ebe
enum Option<T> { Some(T), None }
enum Result<T, E> { Ok(T), Err(E) }
```

* `Option<T>` holds either a value, `Some(value)`, or no value, `None`. A function returns
  an `Option` when it may have nothing to return, such as the position of an element that
  is not in a list.
* `Result<T, E>` holds either the result of an operation that succeeded, `Ok(value)`, or an
  error of type `E` that describes the failure, `Err(error)`. A function returns a `Result`
  when it can fail, such as one that reads a file.
* The two types and the variants `Some`, `None`, `Ok` and `Err` are in scope in every file
  without an import.

Code reads them with `match`, with `if let`, or with their methods. `unwrap()` returns the
value inside `Some` or `Ok` and panics on `None` or `Err`. `unwrap_or(default)` returns
`default` instead of panicking. The other methods (`map`, `and_then`, `ok_or`, `map_err`
and more) are listed in [*The core library*](core-library.md).

```ebe
fn find(names: &Vec<str>, wanted: str) -> Option<usize> {
    for i in 0..names.len() {
        if names[i] == wanted { return Some(i); }
    }
    None
}

match find(&names, "ann") {
    Some(i) => println("found at {}", i),
    None => println("not found"),
}
let percent = parse_percent(text).unwrap_or(0);
```

## The `?` operator

The `?` operator after an expression unwraps a success or returns the failure from the
enclosing function:

* On a `Result`, `expr?` is the value inside `Ok`. On `Err`, the function returns that
  `Err` at once.
* On an `Option`, `expr?` is the value inside `Some`. On `None`, the function returns
  `None` at once. A function that uses `?` on an `Option` must itself return an `Option`,
  or the compiler reports "`?` on an `Option` can only be used in a function that returns
  `Option`".
* Inside a closure, `?` returns from the closure, not from the function around it.

```ebe
fn first_word_len(text: str) -> Option<usize> {
    let word = text.split(" ").next()?;
    Some(word.len())
}
```

### Automatic wrapping of errors

The error type of the expression and the error type of the function can differ. In that
case `?` wraps the error automatically if the function's error type is an enum with
exactly one variant that holds the expression's error type:

```ebe
use core::fs;
use core::io;

enum AppError { Parse(ParseError), Io(io::Error) }
enum ParseError { Empty, BadDigit(u8) }

fn parse(s: str) -> Result<i32, ParseError> {
    if s.len() == 0 { return Err(ParseError::Empty); }
    let mut n = 0;
    for b in s.bytes() {
        if b < 48 || b > 57 { return Err(ParseError::BadDigit(b)); }
        n = n * 10 + (b - 48) as i32;
    }
    Ok(n)
}

fn load(path: str) -> Result<i32, AppError> {
    let text = fs::read_to_string(path)?;   // io::Error  -> AppError::Io
    let n = parse(text.as_str())?;          // ParseError -> AppError::Parse
    Ok(n)
}

fn main() -> Result<(), AppError> {
    println("{}", load("count.txt")?);
    Ok(())
}
```

Otherwise `?` is a compile error, and you convert the error yourself with
`.map_err(..)`. The compiler reports one of two errors:

* "no variant of the function's error type holds it", when no variant holds the error
  type.
* "more than one variant holds that error type", when two or more do.

`.map_err` takes a closure or a function that turns one error into the other. An enum
variant is such a function, so `result.map_err(AppError::Io)` wraps an `io::Error`.

## Returning an error from `main`

`main` can return one of four types. The return type decides the exit status of the
process:

| Return type | Exit status |
|---|---|
| none | 0 when `main` returns. |
| `Result<(), E>` | 0 for `Ok`. For `Err(e)`, the program prints `Error: ` and `e` (formatted as with `{}`) to standard error and exits with status 1. |
| `core::process::ExitCode` | The status that the `ExitCode` holds. |
| `Result<ExitCode, E>` | The status inside `Ok`. An `Err` is printed and exits with status 1, as for `Result<(), E>`. |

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

The parameters that `main` can take are described in
[*Types, variables and control flow*](basics.md#functions-and-main).

## Values that must be used: `#[must_use]`

Ignoring a `Result` is a warning, because an ignored `Result` usually means an ignored
error. `Result` is declared with the attribute `#[must_use]`, and you can put the same
attribute on your own functions and types:

* On a function, `#[must_use]` warns about a call whose result is left unused.
* On a struct or an enum, it warns about any unused value of the type.
* A reason in parentheses is added to the warning.
* Binding the value uses it, so `let _ = parse(text);` does not warn.

```ebe
#[must_use("the handle closes the file when it is dropped")]
fn open_log(path: str) -> File { .. }

open_log("game.log");   // warning: unused result of `open_log`: the handle closes ...
parse(text);            // warning: unused `Result`: handle the error with `?`, `match` or assign it to `_`
```

## Panics

A panic stops the program at once with a message that names the file and line where it
happened:

```text
panic at src/main.ebe:12: division by zero
```

The program prints the message to standard error and aborts. Destructors and `defer`
blocks do not run. Output that `print` and `println` buffered is written out before the
message. In a development build a stack backtrace follows the message (see
[*Panics and backtraces*](../getting-started.md#panics-and-backtraces)).

These panic:

* A call of `panic`, `unreachable` or `todo`.
* A failed assertion.
* An index out of bounds, or a slice range that does not fit.
* An integer division by zero.
* `unwrap()` or `expect()` on `None` or `Err`.

```ebe
panic("unexpected state {}", state);   // prints to standard error and aborts
unreachable();                         // panics with "entered unreachable code"
todo("parsing {}", what);              // panics with "not yet implemented: parsing .."
```

`panic` and `todo` take a format string and arguments, as `println` does (see
[*Format strings*](equality-and-formatting.md#format-strings)).

### Catching panics

`core::panic::catch` runs a closure and returns `Result<R, core::panic::Panic>` instead of
aborting the process. Use it at a boundary where a bug must not terminate a host process,
such as a shared library loaded by another language.

```ebe
use core::panic;

let result = panic::catch(|| -> i32 {
    if bad {
        panic("invalid input");
    }
    42
});
match result {
    Ok(value) => println("{}", value),
    Err(p) => println("{}: {}", p.location(), p.message()),
}
```

- Locks acquired through `core::sync::Mutex`, `core::sync::RwLock`, and `core::sync::Once`
  inside `catch` are released when a panic is caught.
- A `static` initializer in progress when a panic occurs is reset so later accesses can run
  it again.
- Destructors and `defer` blocks in frames skipped by the jump do not run, so resources
  owned only by those frames leak.
- Stack overflows, memory faults, allocator errors, and panics on `wasm32-emscripten`
  still abort.

## Assertions

An assertion checks a condition and panics when it does not hold:

```ebe
assert(count > 0, "expected items, found {}", count);
assert_eq(total, 42, "after {} rounds", rounds);   // on failure prints both values
assert_ne(left, right);
```

* `assert(condition)` panics when the condition is `false`.
* `assert_eq(left, right)` panics when the two values differ. `assert_ne(left, right)`
  panics when they are equal.
* Each takes an optional message after its other arguments. The message is a format
  string with arguments, as for `format`. It is formatted only when the assertion fails.
* A failed `assert_eq` or `assert_ne` shows both values as `{:?}` shows them. When two
  texts that span several lines differ, the lines are compared one by one. When long
  values differ, a mark shows where the first difference is:

```text
panic at src/main.ebe:8: assertion `left == right` failed: after 3 rounds
  left: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
 right: [0, 1, 2, 3, 4, 5, 6, 7, 9, 9]
                                 ^ from here
```

An assertion can compare a `String`, or another type that can be viewed as a `str`, with a
`str`: `assert_eq(format("{}", n), "42")`.

## Reporting the caller's line: `#[track_caller]`

A panic normally reports the line where it happened. A function marked `#[track_caller]`
reports the line that called it instead. This suits a helper that checks its arguments,
because the mistake is in the caller.

```ebe
#[track_caller]
fn check_percent(p: i32) {
    assert(p >= 0 && p <= 100, "{} is not a percentage", p);   // reports the caller's line
}
```

The core library marks `unwrap()` and `expect()` on `Option` and `Result`, and the
`insert`, `remove`, `swap` and `swap_remove` methods of `Vec`. Their panics point at the
line that called them.

* Inside a `#[track_caller]` function, `caller_location()` returns the caller's place as a
  `str`, such as `src/main.ebe:12`. In any other function it returns the place of the
  `caller_location()` call itself.
* When a `#[track_caller]` function calls another one, it passes its own caller on. The
  reported place is the first call from a function that is not marked.
* The attribute goes on functions and on the methods of `impl Type` blocks. It cannot go
  on trait methods, `extern` functions, `#[export]` functions, tests or `main`.
* A `#[track_caller]` function cannot be used as a `fn` pointer. A closure that calls it
  can be.
