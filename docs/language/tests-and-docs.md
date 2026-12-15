# Tests, documentation and warnings

This chapter covers the built-in test framework and `ebe test`, doc comments and `ebe doc`
(including examples that run as tests), and the warnings the compiler gives.

## Tests

A function marked `#[test]` is a test. It takes no arguments, or the `&mut testing::Test`
described below, and returns `()` or `Result<(), E>`. A test fails when it panics or
returns an `Err`. Tests can live in any file, next to the code they check:

```ebe
pub fn area(w: i32, h: i32) -> i32 { w * h }

#[test]
fn area_of_a_rectangle() {
    assert_eq(area(2, 3), 6);
}
```

### Test files

A file whose name ends in `_test.ebe`, such as `src/shapes/area_test.ebe`, holds code for
tests only. It belongs to the package of its directory, so its tests see that package's
private items. It can also hold its own helpers, fixtures and types:

```ebe
// src/shapes/area_test.ebe
struct Fixture { rect: Rect }

fn fixture() -> Fixture { Fixture { rect: Rect { w: 2, h: 5 } } }

#[test]
fn area_of_the_fixture() {
    let f = fixture();
    assert_eq(f.rect.area(), 10);
}
```

* `ebe build` and `ebe run` leave out test files and `#[test]` functions, and an error in a
  test file does not stop them. `ebe check`, `ebe test` and editors report such errors.
* Only tests may use what a test file defines, or call a `#[test]` function.
* An impl of a trait in a test file must be for a type that the tests define, or of a
  trait that the tests define. An impl for a type of the program would change how the
  program behaves while it is tested.
* A directory named `testdata` is not part of any package. It holds the files that tests
  read.
* The tests of `core` and of dependencies are not compiled with a project.

`ebe test` builds the project and runs every test, each in its own process. So a panic
fails one test and not the whole run, and tests do not see each other's environment
variables, working directory or statics. A project does not need a `main` to be tested.

### The `Test` argument

A test can take a `&mut testing::Test` to communicate with the test runner. With it, a test
can report a failure and keep going, which suits a table of cases. It can also run
subtests, register cleanup code and get a scratch directory:

```ebe
use core::testing::Test;

#[test]
fn parses_numbers(t: &mut Test) {
    let cases = [("1", Some(1)), ("x", None), ("-0", Some(0))];
    for (text, want) in cases {
        t.run(text, |t: &mut Test| {
            let got = text.parse_int().ok();
            if got != want {
                t.error(format("parse({:?}) = {:?}, want {:?}", text, got, want));
            }
        });
    }
}
```

| `Test` method | Effect |
|---|---|
| `error(message)`, `fail()` | Reports a failure, with the line it is reported from, and continues. The test fails when it ends. A message is a `str` or a `String`. |
| `fatal(message)` | Reports a failure and ends the test there, after running its cleanups. |
| `log(message)` | Writes a line of output with its source location. The line is shown when the test fails, or with `--show-output`. |
| `skip(reason)` | Ends the test as skipped, with the reason. A test that has already recorded a failure, its own or a subtest's, ends there too and is reported as failed. |
| `run(name, \|t\| ..)` | Runs a subtest. The subtest is reported on its own as `test/name`, and `ebe test test/name` selects it. A failure in it fails the test too. Returns whether the subtest passed. |
| `cleanup(\|\| ..)` | Runs a closure when the test, or the subtest it is called in, ends, also after `fatal` and `skip`. The last cleanup added runs first. |
| `temp_dir()` | Returns a new empty directory, removed when the test ends. |
| `golden(file, actual)` | Compares text with `testdata/<file>` in the test's package directory. `ebe test --update` writes the file instead. |
| `name()`, `failed()` | Return the test's name, and whether it has failed so far. |

A test runs in its own process, and a panic ends that process. So when a subtest panics or
calls `fatal` or `skip`, the whole test ends there and the subtests after it do not run.

### Test attributes

`#[test]` accepts three arguments:

```ebe
#[test(panics = "index out of bounds")]
fn indexing_past_the_end() {
    let v: Vec<i32> = Vec::new();
    println("{}", v[1]);
}

#[test(ignore = "needs a display")]
fn opens_a_window() { .. }

#[test(allow_leaks = "the font cache lives as long as the program")]
fn draws_text() { .. }
```

* `panics = "text"` reverses the test: it passes only when it panics with a message that
  contains the text. The text is required, so a test cannot pass by panicking for another
  reason.
* `ignore`, or `ignore = "reason"`, leaves the test out of a run. The test is reported as
  ignored, with the reason. `ebe test --ignored` runs only the ignored tests, and
  `--include-ignored` runs them with the others.
* `allow_leaks = "reason"` lets the test leave allocated memory that nothing refers to (see
  the next section).

### Leaked memory fails a test

When a test passes in a development build, the
[debug allocator](debugging-memory.md#leak-reports) looks for blocks that were allocated
since the test began and that nothing refers to any more. If there are any, the test fails,
and its output shows where the blocks were allocated:

```text
test leaks ... FAILED

---- leaks ----
ebe: 2 blocks (20 bytes) allocated since the checkpoint are not referred to from anywhere
  2 blocks, 20 bytes, the first allocation #12, allocated at:
    grow_for
    push
    fmt
    lose
    leaks
    main
note: test leaked 2 blocks (20 bytes)
```

* Memory that a static still owns, such as a cache, is referred to and does not count.
* A test that fails for another reason, or is skipped, is not checked.
* A test whose threads are still running when it ends is not checked either, because the
  stacks of those threads are not searched.
* `--leaks warn` lets a leaking test pass with a warning and the report, and `--leaks off`
  turns the check off.
* Leaks are checked on macOS and Linux, and not in release builds.

### Running tests

Tests run in parallel, one per processor core by default, with the project's root as the
working directory and no standard input. When a test fails, the runner shows what it
printed to standard output and standard error, in the order it wrote them. A test that runs
for more than 60 seconds is stopped and fails. A test killed by a signal, or ending with an
unusual exit code, is reported as such.

`ebe test area shape` runs the tests whose name contains `area` or `shape`. A test in the
package `shapes` is named `shapes::area_of_a_rectangle`. After a `/`, a filter selects
subtests, one level at a time: `ebe test parses/x` runs the subtests of `parses` whose name
contains `x`.

| Flag | Effect |
|---|---|
| `--exact` | Filters must match whole test names. |
| `--skip TEXT` | Leaves out the tests whose name contains `TEXT`. |
| `--ignored` | Runs only the tests marked `ignore`. |
| `--include-ignored` | Runs the tests marked `ignore` as well as the others. |
| `--list` | Prints the names of the tests that would run. |
| `--no-run` | Builds the tests and prints how to run each one alone, for a debugger. |
| `--doc` | Runs only the examples in doc comments (see [Examples are tests](#examples-are-tests)). |
| `-j N` | Runs `N` tests at the same time. |
| `--timeout SECS` | Sets the time limit per test, in seconds. `0` means no limit. The default is 60. |
| `--show-output` | Shows what passing tests printed too. |
| `--update` | Lets `golden` write the files it compares with. |
| `--leaks fail\|warn\|off` | Sets what happens to a passing test that leaks memory. The default is `fail`. |
| `--format json` | Reports results as JSON lines, for tools (see below). |
| `--release`, `--backend llvm` | Build the tests as `ebe build` builds programs with the same flags. |
| `--core` | Runs the tests of the core library (the `*_test.ebe` files of `core`) instead of the project's, for work on the compiler. |
| `--coverage` | Counts which lines of the project's own code the tests run (see [Coverage](#coverage)). |

With `--format json`, the runner writes one JSON object per line:

* A `suite` event with `test_count` comes first.
* For each test, a `subtest` event for each of its subtests comes before a `test` event.
  The `test` event has the result (`ok`, `failed`, `ignored` or `skipped`), `name` and
  `exec_time`. It also has `output`, `reason` and `leaked` (with `blocks` and `bytes`) when
  they apply.
* A `suite` event with the totals comes last.

Fields may be added later. None will be removed or change meaning.

### Coverage

`ebe test --coverage` builds the tests so that every function of the project counts how
often each part of it runs. Then it runs the tests and prints a table with a row per file:
the share of the file's lines of code that ran, and the lines that did not.

```text
file           lines      covered  missed lines
src/main.ebe   66.7%         8/12  3, 16, 19-20
total          66.7%         8/12

wrote .ebe/coverage/lcov.info
```

* `.ebe/coverage/lcov.info` holds the same data in the LCOV format, with the number of times
  each line ran and each function was called. Editors (such as the Coverage Gutters
  extension of VS Code) and coverage services read it.
* Only the project's own code is counted. Its test files, `#[test]` functions, dependencies
  and the core library are not.
* The lines counted are those where a statement, or the last expression of a block, starts. A
  line that only closes a block (`}`, `} else {`) is not counted, and neither is a
  function's first line unless its body is on that line too.
* A line counts as run when any code on it ran, so a line with a branch that was never
  taken still counts.
* A function that the tests never call, `main` included, shows as lines that did not run.
* A test that panics records nothing of what it ran. A test that fails through `Test`, or
  ends with `process::exit`, does record it.
* With `--format json`, the table goes to standard error.
* Coverage works with either backend and any profile. The coverage build has its own
  directories, so it does not replace the normal build.
* With `--target ios-sim` or `--target android`, the tests count lines on the device or
  simulator where they run, and the counts from an Android device are copied back.

## Documentation

### Doc comments

A comment that starts with `///` documents the item, field or variant below it. It goes
directly above the item, before the item's attributes. Comments that start with `//!` at
the top of a file document the file. Both kinds are written in Markdown.

The `//!` comment of the file named after its package describes the package. That file is
`src/shapes/shapes.ebe` for the package `shapes`, and the file named after the project for
the root package. It may hold nothing but the comment. When a package has no such file, the
`//!` comments of all its files together describe it.

````ebe
//! Shapes and their sizes.

/// A circle around the origin.
///
/// ```
/// let c = Circle { radius: 1.0 };
/// println("{}", c.area());
/// ```
#[copy]
pub struct Circle {
    /// Distance from the center to the edge.
    pub radius: f64,
}

impl Circle {
    /// The space the circle covers.
    pub fn area(&self) -> f64 { self.radius * self.radius * 3.14159 }
}
````

A code block that names no language is highlighted as Ebe. HTML written in a comment is
shown as text and is not interpreted.

A name in brackets links to that item's page:

* `[Circle]` links to an item of the same package, or to the only item with that name.
* `[shapes::Circle]` names the item with its package.
* `[Circle::area]` links to a method, a field or a variant.

Backticks inside the brackets are allowed. `ebe doc` warns about a bracketed path that names
nothing documented. Other text in brackets, such as `[1, 2]`, stays plain text.

Generated bindings are an exception. A file whose first comment says that it was generated
and must not be edited has comments copied from a C header, where brackets mean other
things, so brackets there are not links. The Markdown output and the website list the
functions and constants of such files one line each.

### `ebe doc`

An editor shows doc comments on hover. `ebe doc` turns them into HTML pages in `.ebe/doc`:

* one page for every package under `src/`
* one page for every `pub` struct, enum and trait, with its fields, variants, methods and the
  traits it implements, and for a trait, the types that implement it
* with the core library, one page for each built-in type (`str`, `i32`, `[T]`), listing the
  methods the core library defines for it

Only `pub` items are shown. Each item shows the file and line where it is declared, and the
`#[cfg(..)]` it is compiled under. Declarations keep their bounds and `where` clauses. In a
declaration, a type or trait that has a page links to it. Types of `core` and of
dependencies link only when they are documented too (`--core`, `--deps`).

| Command | What it does |
|---|---|
| `ebe doc` | Writes the pages and prints the location of `index.html`. |
| `ebe doc --open` | Also opens the pages in the browser. |
| `ebe doc --serve` | Serves the pages at `http://127.0.0.1:8765/` until stopped. Loading a page first brings the pages up to date with the sources, so a reload shows a comment just edited. |
| `ebe doc --serve --port 9000` | Serves on another port. `--port 0` picks a free one. |
| `ebe doc --deps` | Also documents the packages the project depends on. |
| `ebe doc --core` | Documents the core library instead, in `.ebe/doc-core`. |
| `ebe doc --core --deps` | Documents everything: the project, its dependencies and the core library. |
| `ebe doc --libraries` | Documents the libraries the project can use (the core library and the dependencies) without the project, in `.ebe/doc-libraries`. The website's API reference is built this way. |
| `ebe doc --format markdown` | Writes Markdown files instead of HTML pages, in `.ebe/doc-md`: one for each package and each type, trait and built-in type, linked to each other. It is meant for people and programs that read text, such as coding agents. |
| `ebe doc --format json` | Writes a JSON description in `.ebe/doc-json`, from which a website can lay out its own pages: `manifest.json`, `pkg/<package>.json` and `symbols.json`. Links in it are ids such as `ebe:core/struct.Vec#method.push`. `crates/ebe-doc/src/json.rs` describes the format, and its `schema` number goes up whenever the format changes incompatibly. |
| `ebe doc --format html --format markdown` | Writes several formats at once. |
| `ebe doc --out DIR` | Writes to `DIR` instead of `.ebe/doc...`. With several formats, each goes in a directory named after it inside `DIR`. |
| `ebe doc --deny-warnings` | Fails when a link in a doc comment names nothing documented. |
| `ebe doc show NAME` | Prints the documentation of one item as Markdown. `NAME` is a package (`core::http`), a type (`core::Vec`, or `Vec` when only one item has that name), or a function, method, field or variant (`core::Vec::push`). It searches the project, its dependencies and the core library, and lists the matches when a name is ambiguous. |

The pages describe declarations, which do not depend on function bodies. So `ebe doc` works
even while a function body does not compile. `ebe check` is the command that reports such
errors.

### Examples are tests

`ebe test` builds and runs every Ebe code block in the project's doc comments as a test,
after the project's `#[test]` functions. `ebe test --doc` runs only the examples. They are
built in a copy of the project under `.ebe/doctest`, so each example is code of the package
it documents and sees what that package sees.

#### How a code block becomes a test

* The block's statements become the test's body. Its `use` lines and its items (`struct`,
  `impl`, `fn` and others) go before the test.
* A block with a `fn main` keeps all its items, and the test calls `main`. When `main` takes
  the program's arguments, the test passes it an empty list.
* The package and its dependencies can be named without a `use`, as in
  `raylib::init_window(..)`.
* A `?` in the block's statements fails the test with the error, whatever its type. So an
  example reads like its users' code.

#### Which code blocks are examples

| Code block | Treated as |
|---|---|
| a fence with no language, or with `ebe` | an example |
| an indented code block | an example, since the pages show it as Ebe |
| a fence followed by `ignore` | not run or built |
| a fence followed by `no_run` | built but not run |
| a fence followed by `should_panic` | an example that passes only if it panics |
| a fence that names another language (`text`, `toml`) | not an example |

A `////` comment is not a doc comment, so code in it is not an example.

A line that starts with `# ` is part of the example but is not shown on the page. For
example, `# let base = 3;` sets up a value that the shown lines use.

#### Checking results and output

An example can state the values it produces, and the test checks them:

```ebe
let p = Path::new("src/net/tcp.ebe");
p.file_name()                 // => Some("tcp.ebe")
let ext = p.extension();      // => Some("ebe")
println("{}", p.file_name().unwrap());
// Output:
// tcp.ebe
```

* A statement followed by `// => text` passes when its value, formatted with `{:?}`, is
  `text`. After `let name = …;`, the value of `name` is checked.
* A closing comment that starts with `// Output:` holds the lines the example prints, with
  `//` alone for an empty line. The test passes only when the example prints exactly those
  lines, ignoring spaces at the ends of lines and empty lines at the end.
* The pages show the printed lines under the code, separate from it.

#### Showing code from a file

Instead of holding code, a code block can show code from a file of the package. So a longer
example stays a real program, which is built, formatted and edited like any other:

````text
/// ```ebe file="examples/blink.ebe" region="open"
/// ```
````

The pages show the lines of `examples/blink.ebe` between `// region: open` and
`// endregion`, without the indentation they share, and name the file they come from.
Without `region`, the whole file is shown. Region markers are left out wherever the file is
shown. `ebe doc` warns about a file or region that does not exist. Such a block does not
become a test. The file it shows is tested instead.

#### Core examples and test names

* `ebe test --doc --core` runs the core library's examples. They are written the way users
  write them (`use core::json;`), and each is built in a separate package beside the library.
* An error in an example is reported at its line in the doc comment.
* Tests are named after their source path and fence line. For example,
  `geo::doc_geo__shapes_line_12` comes from line 12 of `src/geo/shapes.ebe`.
  `ebe test --doc --list` shows the names, which `--exact` accepts.

## Warnings

The compiler warns about:

* a variable or import that is never used
* a `mut` that is not needed
* code after a statement that never finishes
* a `match` arm that can never match
* a `Result` that is ignored
* a struct that another order of its fields would make at least a tenth smaller, and an enum
  with one variant much larger than the others (see
  [*Memory layout*](memory-layout.md#padding-the-compiler-warns-about))

A variable whose name starts with `_` is never reported as unused. Warnings are given only
for the project's own files, not for its dependencies.

When the compiler cannot find a name, the error suggests the closest name it knows. An error
about using a moved value points at the place where the value was moved.
