# Equality, ordering, hashing, formatting

`==`, ordering, hashing and `{}` formatting are derived structurally for every type; there is
nothing to implement. A struct prints as `Point { x: 1.0, y: 2.0 }`, an enum as `Circle(2.0)`.
A type that wants something else says so with an impl (see [*The traits the language knows*](generics-and-traits.md#the-traits-the-language-knows)).

`<`, `<=`, `>` and `>=` work on any two values of the same type. Numbers and characters order
by value, `false` before `true`, text and sequences element by element (a prefix before what
it starts). A struct orders by its fields in the order they are declared, the first
difference deciding; the variants of an enum order as declared, so `Some(x) < None`. Raw and
function pointers have no order.

Formatted output is built into the language. The format string must be a literal and its `{}`
placeholders are checked against the arguments at compile time (`{{` and `}}` are literal
braces):

```ebe
println("{} items, total {}", count, total);   // also print, eprintln, eprint
let label: String = format("{}-{}", prefix, id);
format_into(&mut report, "{} lines\n", lines);   // appends to an existing String
assert(count > 0, "expected items, found {}", count);
assert_eq(total, 42, "after {} rounds", rounds); // on failure prints both values; also assert_ne
panic("unexpected state {}", state);             // prints to stderr and aborts
unreachable();                                   // panics with "entered unreachable code"
todo("parsing {}", what);                        // panics with "not yet implemented: parsing .."
```

A placeholder can say how its value is laid out:

| Placeholder | Meaning |
|---|---|
| `{:8}`, `{:<8}`, `{:>8}`, `{:^8}` | Pad to 8 characters: default (numbers right, the rest left), left, right, centre. |
| `{:*>8}` | Pad with `*` instead of spaces. |
| `{:05}` | Pad a number with zeros after its sign. |
| `{:.2}` | A float with exactly two decimals, rounded half to even from its exact value. |
| `{:e}`, `{:.3e}`, `{:E}` | A float in scientific notation: `1.5e3`, `1.500e3`, `1.5E3`. |
| `{:x}`, `{:X}`, `{:b}`, `{:o}` | An integer in hexadecimal, binary or octal; `{:#x}` adds the `0x`. |
| `{:?}` | For debugging: strings and characters in quotes, escaped, wherever they are in the value (`Some("a\nb")`, `['x', 'y']`); everything else as with `{}`. A type with its own `Fmt` looks the same either way. |

`{}` prints a float with the fewest digits that read back as the same number: `0.1`,
`0.30000000000000004`, `1.0`, and an `f32` with the fewest that read back as the `f32`
(`0.1f32` is `0.1`). From 1e-5 up to 1e16 it is written out (`123456.789`, `0.00001`);
outside that it is in scientific notation (`1e16`, `1.5e-7`). `-0.0`, `NaN`, `inf` and
`-inf` print as such.

They combine in that order: `{:>10.3}`, `{:#010x}`, `{:>8?}`. `debug_into(&value, &mut out)`
appends what `{:?}` shows, as `fmt_into` appends what `{}` shows.

`assert_eq(left, right)` and `assert_ne` take a message after the two values, formatted as
`format` would, and made only when the assertion fails. A failure shows both values as
`{:?}` shows them; when text that spans several lines differs, its lines are compared one by
one, and when long values differ a mark shows where:

```text
panic at src/main.ebe:8: assertion `left == right` failed: after 3 rounds
  left: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
 right: [0, 1, 2, 3, 4, 5, 6, 7, 9, 9]
                                 ^ from here
```

A `String` (or another type that views itself as a `str`) can be compared with a `str` in an
assertion: `assert_eq(format("{}", n), "42")`.

A panic, a failed assertion, an index out of bounds and an integer division by zero all stop
the program with a message that says where it happened:
`panic at src/main.ebe:12: division by zero`.

A function marked `#[track_caller]` reports the place it was called from instead, which is
what a helper that checks its arguments wants: `unwrap()` and `expect()` on `Option` and
`Result`, and `Vec`'s `insert`, `remove`, `swap` and `swap_remove`, are marked, so their
panics point at the line that called them.

```ebe
#[track_caller]
fn check_percent(p: i32) {
    assert(p >= 0 && p <= 100, "{} is not a percentage", p);   // reports the caller's line
}
```

* Inside such a function, `caller_location()` gives that place as a `str` (`src/main.ebe:12`);
  elsewhere it gives its own.
* A `#[track_caller]` function that calls another passes its own caller on, so the place is
  the first call from code that is not marked.
* The attribute goes on functions and on methods of `impl Type` blocks, not on trait
  methods, `extern` functions, tests or `main`. Such a function cannot be taken as a `fn`
  pointer; a closure that calls it can be.
