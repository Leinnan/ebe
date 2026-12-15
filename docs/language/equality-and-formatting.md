# Equality, ordering, hashing and formatting

This chapter covers what every Ebe type can do without any code you write: compare with
`==`, order with `<`, hash, and print. It then describes format strings and their placeholders.
Assertions and panics are covered in [*Errors*](errors.md#panics).

## What every type gets

The compiler derives `==`, ordering, hashing and `{}` formatting for every type. A derived
operation works on the structure of the value: it compares, hashes or prints the fields
one by one. You do not write any code for it.

A struct prints as `Point { x: 1.0, y: 2.0 }`, and an enum value as `Circle(2.0)`. To
compare, hash or print a type differently, implement the matching trait for it (see
[*The traits the language knows*](generics-and-traits.md#the-traits-the-language-knows)).

### Ordering

`<`, `<=`, `>` and `>=` work on any two values of the same type:

| Values | Order |
|---|---|
| Numbers and characters | By value. |
| `bool` | `false` before `true`. |
| Text and sequences | Element by element. A prefix comes before a longer value that starts with it. |
| Structs | By their fields, in the order the fields are declared. The first field that differs decides. |
| Enums | By variant, in the order the variants are declared, so `Some(x) < None`. Values of the same variant compare by their fields. |
| Raw pointers and function pointers | No order. |

Two floats compare as IEEE 754 defines. A NaN is not less than, greater than or equal to
anything, so `<`, `<=`, `>`, `>=` and `==` all return `false` for it.

Inside a struct, an enum, a tuple or an array, floats have a total order instead, so that
such values can be sorted. It is IEEE's `totalOrder`: `-0.0` comes before `0.0`, a NaN comes
after infinity, and a NaN ranks level with itself. So for a value `p` that holds a NaN,
`p <= p` and `p >= p` are `true`, although `p == p` is `false`.

## Format strings

Formatted output is built into the language. A format string holds text with `{}`
placeholders, and each placeholder is replaced by the next argument:

```ebe
println("{} items, total {}", count, total);   // also print, eprintln, eprint
let label: String = format("{}-{}", prefix, id);
format_into(&mut report, "{} lines\n", lines);   // appends to an existing String
```

* `println` and `print` write to standard output, `eprintln` and `eprint` to standard
  error. The `ln` forms add a newline.
* `format` returns a new `String`. `format_into` appends to a `String` that you pass by
  `&mut`.
* The format string must be a string literal. The compiler checks its placeholders against
  the arguments: a missing or extra argument is a compile error.
* `{{` and `}}` stand for literal braces.

`fmt_into(&value, &mut out)` appends to the `String` `out` what `{}` shows for `value`.
`debug_into(&value, &mut out)` appends what `{:?}` shows. Both are useful when you
implement `Fmt` for a type that contains other values.

### Placeholder options

Options after a colon in a placeholder set how its value is laid out:

| Placeholder | Meaning |
|---|---|
| `{:8}`, `{:<8}`, `{:>8}`, `{:^8}` | Pad to 8 characters. The default aligns numbers right and everything else left. `<` aligns left, `>` right and `^` in the center. |
| `{:*>8}` | Pad with `*` instead of spaces. |
| `{:05}` | Pad a number with zeros after its sign. |
| `{:.2}` | A float with exactly two decimals, rounded half to even from its exact value. |
| `{:e}`, `{:.3e}`, `{:E}` | A float in scientific notation: `1.5e3`, `1.500e3`, `1.5E3`. |
| `{:x}`, `{:X}`, `{:b}`, `{:o}` | An integer in hexadecimal (lower or upper case), binary or octal. `{:#x}` adds the prefix `0x`, and `#` with `b` or `o` adds `0b` or `0o`. |
| `{:?}` | The value for debugging. Strings and characters are printed in quotes and escaped, wherever they are in the value: `Some("a\nb")`, `['x', 'y']`. Everything else prints as with `{}`. A type with its own `Fmt` impl prints the same with either placeholder. |

The options combine in this order: fill and alignment, `#`, `0`, width, precision, and
then the kind (`x`, `X`, `b`, `o`, `e`, `E` or `?`). For example: `{:>10.3}`,
`{:#010x}`, `{:>8?}`.

### How floats print

`{}` prints a float with the fewest digits that read back as the same number: `0.1`,
`0.30000000000000004`, `1.0`. An `f32` prints with the fewest digits that read back as the
same `f32`, so `0.1f32` prints as `0.1`.

Floats from 1e-5 up to 1e16 are written out in full (`123456.789`, `0.00001`). Floats
outside that range use scientific notation (`1e16`, `1.5e-7`). `-0.0`, `NaN`, `inf` and
`-inf` print as written here.
