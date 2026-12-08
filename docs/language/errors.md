# Errors: `Result`, `Option` and `?`

`Result<T, E>` and `Option<T>` are ordinary enums from `core` that the compiler knows about.

* `expr?` unwraps `Ok`/`Some` or returns the failure from the enclosing function.
* When the function's error type differs from the propagated one, `?` wraps the error
  automatically if the function's error type is an enum with exactly one variant holding that
  type. Otherwise it is a compile error and you convert explicitly with `.map_err(..)`.
* Ignoring a `Result` is a warning: `Result` is `#[must_use]` (see
  [*Structs*](structs-enums-closures.md)), and so can your own types and functions be.
* `main` may return `Result<(), E>`; an `Err` is printed and the process exits with status 1.
  `Result<ExitCode, E>` does the same, and gives the status of `Ok`.

```ebe
enum AppError { Parse(ParseError), Io(io::Error) }

fn load(path: str) -> Result<i32, AppError> {
    let text = io::read_file(path)?;     // io::Error   -> AppError::Io
    let n = parse(text.as_str())?;       // ParseError  -> AppError::Parse
    Ok(n)
}
```
