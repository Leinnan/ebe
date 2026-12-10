# Tests, documentation and warnings

## Tests

A function marked `#[test]` is a test. It takes nothing, or the `&mut testing::Test`
described below, and returns `()` or `Result<(), E>`; it fails when it panics or returns an
`Err`. Tests can live in any file, next to the code they check:

```ebe
pub fn area(w: i32, h: i32) -> i32 { w * h }

#[test]
fn area_of_a_rectangle() {
    assert_eq(area(2, 3), 6);
}
```

A file whose name ends in `_test.ebe`, such as `src/shapes/area_test.ebe`, holds code for
tests only. It belongs to the package of its directory, so its tests see that package's
private items, and it can hold helpers, fixtures and types of its own:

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
  test file does not stop them; `ebe check`, `ebe test` and editors report it.
* Only tests may use what a test file defines, or call a `#[test]` function. An impl of a
  trait in a test file must be for a type or of a trait the tests define, as an impl for a
  type of the program would change how the program behaves while it is tested.
* A directory named `testdata` is not part of any package: it is where the files tests
  read belong.
* The tests of `core` and of dependencies are not compiled with a project.

`ebe test` builds the project and runs every test, each in a process of its own, so a panic
fails one test and not the run, and tests do not see each other's environment variables,
working directory or statics. A project does not need a `main` to be tested.

A test can take a `&mut testing::Test` to talk to the test runner. With it a test reports a
failure and goes on, which suits a table of cases, and it can run subtests, clean up after
itself and get a scratch directory:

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

| `Test` | |
|---|---|
| `error(message)`, `fail()` | Report a failure (with the line it is reported from) and go on; the test fails when it ends. A message is a `str` or a `String`. |
| `fatal(message)` | Report a failure and end the test there, after its cleanups. |
| `log(message)` | A line of output, with its place: shown when the test fails, or with `--show-output`. |
| `skip(reason)` | End the test as skipped, saying why. |
| `run(name, \|t\| ..)` | Run a subtest, reported on its own as `test/name` and chosen by `ebe test test/name`; a failure in it fails the test too. Gives whether it passed. |
| `cleanup(\|\| ..)` | Run a closure when the test, or the subtest it is called in, ends, also after `fatal` and `skip`; the last added runs first. |
| `temp_dir()` | A new empty directory, removed when the test ends. |
| `golden(file, actual)` | Compare text with `testdata/<file>` in the test's package directory; `ebe test --update` writes the file instead. |
| `name()`, `failed()` | The test's name, and whether it has failed so far. |

A test runs in a process of its own and a panic ends that process, so when a subtest panics
or calls `fatal` or `skip`, the test ends there and the subtests after it do not run.

`#[test]` takes three arguments:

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

* `panics = "text"` turns the test around: it passes only when it panics with a message
  that contains the text. The text is required, so a test cannot pass by panicking for
  another reason.
* `ignore`, or `ignore = "reason"`, leaves the test out of a run; it is reported as
  ignored, with the reason. `ebe test --ignored` runs only such tests, and
  `--include-ignored` runs them with the others.
* `allow_leaks = "reason"` lets the test leave memory allocated that nothing refers to
  (below).

**Leaked memory fails a test.** When a test passes in a development build, the
[debug allocator](ownership.md#leak-reports) looks for blocks allocated since the test
began that nothing refers to any more. If there are any, the test fails, and its output
shows where they were allocated:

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

Memory a static still owns, such as a cache, is referred to and does not count. A test that
fails for another reason or is skipped is not looked at, and neither is one whose threads are
still running when it ends, since their stacks are not searched. `--leaks warn` lets such a
test pass with a warning and the report, and `--leaks off` does not look. Leaks are looked
for on macOS and Linux, not in release builds.

Tests run side by side, one per core (`-j N` sets how many), with the project's root as the
working directory and no standard input. What a test prints, to standard output and standard
error in the order it wrote them, is shown when it fails. A test that runs for more than 60
seconds is stopped and fails (`--timeout SECS`, 0 for no limit); a test killed by a signal or
ending with an unusual exit code says so.

* `ebe test area shape` runs the tests whose name contains `area` or `shape`; a test in the
  package `shapes` is named `shapes::area_of_a_rectangle`. `--exact` makes the names match
  whole, and `--skip TEXT` leaves tests out. After a `/`, a filter chooses subtests, a level
  at a time: `ebe test parses/x` runs the subtests of `parses` whose name contains `x`.
* `--update` lets `golden` write the files it compares with.
* `--list` prints the names of the tests that would run.
* `--show-output` shows what passing tests printed too.
* `--format json` reports as JSON lines for tools: a `suite` event with `test_count` first,
  a `test` event per test (`ok`, `failed`, `ignored`, `skipped`, with `name`, `exec_time`,
  and `output`, `reason` and `leaked` (`blocks` and `bytes`) when there are any) after a
  `subtest` event for each of its subtests, and a `suite` event with the totals last.
  Fields may be added later; none will be removed or change meaning.
* `--release` and `--backend llvm` build the tests as `ebe build` builds programs.
* `--core` runs the tests of the core library instead of the project's, for work on the
  compiler: they are the `*_test.ebe` files of `core`.
* `--coverage` counts which lines of the project's own code the tests run (below).

**Coverage.** `ebe test --coverage` builds the tests so that every function of the project
counts how often each part of it runs, runs them, and prints a table of each file: the share
of its lines with code that ran, and the lines that did not.

```text
file           lines      covered  missed lines
src/main.ebe   66.7%         8/12  3, 16, 19-20
total          66.7%         8/12

wrote .ebe/coverage/lcov.info
```

`.ebe/coverage/lcov.info` holds the same in the LCOV format, with how many times each line
ran and each function was called, for editors (such as the Coverage Gutters extension of VS
Code) and coverage services. Only the project's own code is counted: not its test files or
`#[test]` functions, its dependencies or the core library. A line counts as run when any
code on it ran, so a line with a branch that was never taken still counts. A function the
tests never call, `main` included, shows as lines not run. A test that panics writes
nothing of what it ran; one that fails through `Test` or ends with `process::exit` does.
With `--format json` the table goes to standard error. Coverage works with either backend
and profile; the build has its own directories, so it does not replace the plain one. With
`--target ios-sim` or `--target android` the tests count where they run, and what an
Android device counted is brought back from it.

## Documentation

A comment that starts with `///` documents the item, field or variant below it. It stands
directly above the item, before its attributes. Comments that start with `//!` at the top of
a file document the file. The `//!` comment of the file named after its package
(`src/shapes/shapes.ebe` for `shapes`, the project's name for the root package) says what
the package is about; a file that holds nothing else is fine. Without such a file, the `//!`
comments of all the package's files together describe it. Both kinds are written in
Markdown:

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
    /// Distance from the centre to the edge.
    pub radius: f64,
}

impl Circle {
    /// The space the circle covers.
    pub fn area(&self) -> f64 { self.radius * self.radius * 3.14159 }
}
````

An editor shows these comments on hover, and `ebe doc` turns them into pages in `.ebe/doc`:
one for every package under `src/`, and one for every `pub` struct, enum and trait, with its
fields, variants, methods, the traits it implements and, for a trait, the types that
implement it. With the core library, the built-in types (`str`, `i32`, `[T]`) have pages of
the methods it gives them. Only what is `pub` is shown, each with the file and line it is
declared at and the `#[cfg(..)]` it is kept under. In a declaration, a type or trait that
has a page links to it; types of `core` and of dependencies link only when they are
documented too (`--core`, `--deps`). Declarations keep their bounds and `where` clauses.

A code block that names no language is coloured as Ebe. HTML written in a comment is shown as
text and not interpreted.

A name in brackets links to its page: `[Circle]` (an item of the same package, or the only
one of that name), `[shapes::Circle]` (by its package), `[Circle::area]` (a method, field or
variant), with or without backticks inside. `ebe doc` warns about a bracketed path that
names nothing documented; other text in brackets, such as `[1, 2]`, is left as it is.

**Examples are tests.** `ebe test` builds and runs every Ebe code block in the project's doc
comments as a test, after the project's `#[test]` functions (`ebe test --doc` runs only the
examples). They are built in a copy of the project under `.ebe/doctest`, so the example is
code of the package it documents and sees what that package sees:

* The block's statements are the test's body; its `use` lines and its items (`struct`,
  `impl`, `fn` and the rest) go before the test. A block with a `fn main` keeps its items,
  and the test calls `main` (with no arguments, when it takes the program's).
* The package and its dependencies can be named without a `use`, as `raylib::init_window(..)`,
  and a `?` in the block's statements fails the test with the error, whatever its type, so an
  example reads as its users' code would.
* After the opening fence, `ignore` leaves the example out, `no_run` only builds it, and
  `should_panic` makes it pass only by panicking. A block that names another language
  (`text`, `toml`) is not an example. An indented block is one, as it is Ebe on the pages,
  and so is a fence with no language; a `////` comment is not a doc comment.
* A line that starts with `# ` is part of the example but not of the page: `# let base =
  3;` sets up what the shown lines use.
* An example can say what it gives, and the test checks it:

  ```ebe
  let p = Path::new("src/net/tcp.ebe");
  p.file_name()                 // => Some("tcp.ebe")
  let ext = p.extension();      // => Some("ebe")
  println("{}", p.file_name().unwrap());
  // Output:
  // tcp.ebe
  ```

  A statement followed by `// => text` passes when its value, shown with `{:?}`, is `text`;
  after `let name = …;` it is `name` that is checked. A closing comment that starts with
  `// Output:` holds the lines the example prints, `//` alone for an empty one; the test
  passes only when it prints those lines (spaces at their ends and empty lines at the end
  aside). The pages show the printed lines under the code, apart from it.
* A block can show code from a file of the package instead of code of its own, so a longer
  example stays a real program that is built, formatted and edited like any other:

  ````text
  /// ```ebe file="examples/blink.ebe" region="open"
  /// ```
  ````

  The pages show the lines of `examples/blink.ebe` between `// region: open` and
  `// endregion` (without `region`, the whole file), less the indentation they share, and
  say which file they come from. Region markers are left out wherever the file is shown. A
  file or region that is not there is a warning of `ebe doc`. Such a block is not a test
  of its own: the file is.
* `ebe test --doc --core` runs the core library's examples. They are written as its users
  write them (`use core::json;`), and each is built in a package of its own beside the
  library's.
* An error in an example is reported at its line in the doc comment. The tests are named
  after their source path and fence line. For example, `geo::doc_geo__shapes_line_12`
  comes from line 12 of `src/geo/shapes.ebe`. Use `ebe test --doc --list` to see the names
  accepted by `--exact`.

| Command | What it does |
|---|---|
| `ebe doc` | Write the pages and print where `index.html` is. |
| `ebe doc --open` | Also show them in the browser. |
| `ebe doc --serve` | Serve them at `http://127.0.0.1:8765/` until stopped. Loading a page brings the pages up to date with the sources first, so a reload shows the comment just edited. |
| `ebe doc --serve --port 9000` | Serve on another port; `--port 0` picks a free one. |
| `ebe doc --deps` | Also document the packages the project depends on. |
| `ebe doc --core` | Document the core library instead, in `.ebe/doc-core`. |
| `ebe doc --core --deps` | Document everything: the project, its dependencies and the core library. |
| `ebe doc --libraries` | Document the libraries the project can use, core and the dependencies, without the project, in `.ebe/doc-libraries`. The website's API reference is written this way. |
| `ebe doc --format markdown` | Write Markdown files instead of pages, in `.ebe/doc-md`: one for each package and each type, trait and built-in type, linked to each other. For people and programs that read text, such as coding agents. |
| `ebe doc --format json` | Write a JSON description for a website to lay out its own pages from, in `.ebe/doc-json`: `manifest.json`, `pkg/<package>.json` and `symbols.json`. Links in it are ids such as `ebe:core/struct.Vec#method.push`; the format is described in `crates/ebe-doc/src/json.rs` and its `schema` number goes up whenever it changes incompatibly. |
| `ebe doc --format html --format markdown` | Write several formats at once. |
| `ebe doc --out DIR` | Write to `DIR` in place of `.ebe/doc...`; with several formats, a directory named after each below it. |
| `ebe doc --deny-warnings` | Fail when a link in a doc comment names nothing documented. |
| `ebe doc show NAME` | Print the documentation of one thing as Markdown: a package (`core::http`), a type (`core::Vec`, or `Vec` when only one thing is called that), or a function, method, field or variant (`core::Vec::push`). It looks in the project, its dependencies and the core library; a name that could mean several things lists them. |

The pages describe declarations, which do not depend on function bodies, so `ebe doc` also
works while a body does not compile. `ebe check` is the command that reports errors.

The comments of generated bindings (a file whose first comment says it was generated and is
not to be edited) come from a C header, where brackets mean other things: they are not
links there. The Markdown and the website list such functions and constants one line each.

## Warnings

The compiler warns about a variable or import that is never used, a `mut` that is not needed,
code after a statement that never finishes, a `match` arm that can never match and a
`Result` that is ignored. A variable whose name starts with `_` is never reported. Warnings
are only given for the project's own files, not for its dependencies.

Errors about a name the compiler cannot find suggest the closest name it does know, and a use
of a moved value points at the place the value was moved.
