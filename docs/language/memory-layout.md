# Memory layout

This chapter describes how many bytes a value takes and where each of its fields is. The
compiler never reorders fields, so the layout of a type follows from its declaration. Three
tools show it: hover in an editor, `ebe inspect layout` on the command line, and the
`inspect_layout` tool for coding agents.

## The rules

* A struct holds its fields in the order they are declared. Each field starts at the next
  offset that is a multiple of its alignment, and the bytes skipped are padding. The
  struct's alignment is the largest of its fields', and its size is rounded up to a
  multiple of it.
* An enum is a 4-byte tag, then room for its largest variant. The fields of a variant are
  placed after the tag like the fields of a struct. Every value of the enum has the size of
  the largest variant. An enum without fields takes 4 bytes.
* Ebe has no niches, which are unused bit patterns that some languages use to store the tag.
  `Option<Box<T>>` is a tag and a pointer, so it takes 16 bytes, not 8.
* A tuple is laid out as a struct of its elements, and `[T; N]` is `N` values of `T`.
* A `#[simd]` type of the core library (`Vec4`, `Quat`, `F32x4`) is aligned to 16 bytes.

| Type | Size | Alignment |
|---|---|---|
| `bool`, `u8`, `i8` | 1 | 1 |
| `u16`, `i16` | 2 | 2 |
| `u32`, `i32`, `f32`, `char` | 4 | 4 |
| `u64`, `i64`, `f64` | 8 | 8 |
| `usize`, `isize`, `&T`, `*T`, `Box<T>`, `fn(..)` | 8 (4 in the browser) | the same |
| `str`, `[T]`, `&dyn Trait`, `Box<dyn Trait>` | two pointers: 16 | 8 |
| `String`, `Vec<T>` | a pointer and two `usize`: 24 | 8 |
| `Option<u8>` | 8 | 4 |
| `Option<u64>`, `Option<Box<T>>` | 16 | 8 |

Only the size of a pointer differs between targets. It is 8 bytes on arm64 and x86-64, and 4
bytes in the browser (`wasm32`).

In a program, `size_of::<T>()` and `align_of::<T>()` return the same numbers.

## Plain data

A type is `Plain` when its values are their bytes: every pattern of bytes of its size is a
value, and none of its bytes is padding. `core::bytes` views such values as bytes and bytes
as such values without a copy, which is how a program reads vertices or a table straight out
of a file.

```ebe
use core::bytes;

struct Point {
    pub x: f32,
    pub y: f32,
}

fn main() {
    let points = [Point { x: 1.0, y: 2.0 }, Point { x: 3.0, y: 4.0 }];
    let raw = bytes::bytes_of(points.as_slice());
    let back: [Point] = bytes::view(raw).unwrap();
    println("{} bytes, {}", raw.len(), back[1].y);      // 16 bytes, 4
}
```

The compiler derives `Plain`, as it derives `Send`:

| Type | `Plain` |
|---|---|
| `u8` to `u128`, `i8` to `i128`, `f32`, `f64`, `()` | yes |
| `[T; N]` | when `T` is |
| a tuple or a struct | when every field is, every field is `pub`, and there is no padding |
| a generic struct | when in addition its fields all have one type, or it has one field |
| `usize`, `isize` | no: their size differs between targets |
| `bool`, `char`, enums | no: some bytes are not values of them |
| `str`, `[T]`, `&T`, `*T`, `Box<T>`, `Vec<T>`, `dyn`, closures | no: they hold addresses |

A private field may have to keep a rule, such as an index that is always in range, which
bytes from a file would break. A type that accepts any bytes all the same promises so with
`unchecked impl Plain for Type {}`, and a type that must not be made from bytes says
`impl !Plain for Type {}`.

`view` returns `None` when the bytes are not a whole number of values or do not start at a
multiple of the type's alignment. Numbers are stored with their lowest byte first on every
target that Ebe builds for.

## Showing the layout of a type

Hover over the name of a type, in any editor that runs `ebe lsp`:

```ebe
struct Particle {   // size 48, align 8
    alive: bool,    // offset 0, size 1
                    // 7 bytes padding
    pos: [f64; 3],  // offset 8, size 24
    id: u32,        // offset 32, size 4
    kind: u8,       // offset 36, size 1
                    // 3 bytes padding
    mass: f64,      // offset 40, size 8
}
```

Below the fields, hover shows `size 48, align 8, padding 10 (21%)`. When another order of the
fields is smaller, it also shows `reorder to 40 bytes: pos, mass, id, alive, kind`.

* An enum shows its tag and the size that each variant uses.
* A field shows its offset.
* A variable, a constant, a static or a type alias shows the size of its type. This is where
  to see the size of an array or of a generic type with its arguments:
  `let grid: [Particle; 1024]  // size 49152 (48 KiB), align 8`.
* The declaration of a generic type shows `layout depends on T` when its layout depends on
  its parameters.

### On the command line

```sh
ebe inspect layout Particle
```

```text
struct Particle  root::Particle  (src/main.ebe:1)
  offset    size  align  field
       0       1      1  alive: bool
       1       7         (padding)
       8      24      8  pos: [f64; 3]
      32       4      4  id: u32
      36       1      1  kind: u8
      37       3         (padding)
      40       8      8  mass: f64
size 48, align 8, padding 10 (21%)
reorder to 40 bytes: pos, mass, id, alive, kind
```

For a struct larger than 64 bytes, the table marks where each cache line starts and which
fields cross one. For a type whose size differs with 4-byte pointers, the output ends with a
line such as `with 4-byte pointers: size 12, align 4`.

| Command | What it shows |
|---|---|
| `ebe inspect layout Particle` | A type by name, or by path: `game::Particle`, `core::Vec`. |
| `ebe inspect layout "Option<Box<Node>>"` | A type expression. Its names are resolved as in the project's first source file. |
| `ebe inspect layout --file src/main.ebe --line 12 --column 9` | The type of the variable, field, expression or type name at that position. `--offset` takes a byte offset instead. |
| `ebe inspect layout --all` | Every struct and enum of the project, one per line. `--sort size` (the default), `padding`, `avoidable` or `name`; `--limit N`; `--scope deps` adds the dependencies and `--scope all` the core library. |
| `--format json` | The full description, as a JSON list. |

```sh
ebe inspect layout --all --sort avoidable
```

```text
    size  align  padding  avoidable  type
      48      8       10          8  root::Particle
      24      8        4          0  root::Event
```

`avoidable` is how many bytes another order of the fields would save in each value.

### JSON output

The JSON object of one type has these fields:

| Field | Meaning |
|---|---|
| `name`, `path`, `kind`, `file`, `line` | The type's name, its kind (`struct`, `enum`, `array`, `primitive` or `pointer`) and where it is declared. |
| `status` | `{"state": "known"}`; `{"state": "depends_on", "params": ["T"]}` for a generic type whose layout depends on its parameters; `{"state": "unknown", "reason": ".."}` for a type that contains itself or names something that does not exist. The sizes are valid only when the state is `known`. |
| `size`, `align`, `pointer_bytes` | In bytes, for the project's target. |
| `fields` | For a struct: `name`, `ty`, `offset`, `size`, `align`, and `padding_after` when padding follows. |
| `tag`, `variants` | For an enum: the position of the tag, and for each variant its `name`, the `size` it uses and its `fields`. |
| `element` | For an array: the type, the number and the size of its elements. |
| `padding` | The `total` bytes of padding, the `avoidable` bytes that another order would save, and the `holes` (`after` which field, `offset`, `size`). |
| `best_order` | When another order is smaller: the `fields` in that order and the resulting `size`. |
| `order_fixed` | The reason the order must not change, even when there is a `best_order`: `keep_order`, `reflect`, `extern` or `simd`. |
| `other_pointer` | The size and alignment with the other pointer width, when they differ. |
| `is_copy`, `needs_drop` | Whether values are copied instead of moved, and whether dropping one runs code. |

The MCP server of `ebe inspect mcp` returns the same data from the tool `inspect_layout`. It
accepts `type`, or `file` with `line` and `column`. Without either, it returns the list of
all types. In VS Code, **Ebe: Show Memory Layout** draws the type at the cursor, with its
bytes to scale.

## Padding the compiler warns about

When the most strictly aligned fields come first, there is no padding between fields, only at
the end, where the size is rounded up. The compiler warns when that order would make a
struct at least a tenth smaller:

```text
warning[avoidable-padding]: struct `Particle` takes 48 bytes, 8 of them padding that another field order avoids: as `pos, mass, id, alive, kind` it takes 40; mark it `#[keep_order]` if the order matters
```

The editor offers the change as a quick fix for the warning, *Reorder fields to save 8 bytes
(48 → 40)*. It also offers it as a refactoring on the name of any struct that would be
smaller. Each field moves with its comments and attributes.

### Keeping an order: `#[keep_order]`

The order of the fields affects more than the layout. A struct also prints its fields,
compares them with `<`, and drops them in that order, so code can depend on it. The order
also matters when something else reads the bytes of the struct, such as a file format, the
GPU, or a C library. Mark such a struct with `#[keep_order]`:

```ebe
#[keep_order]
struct Header {
    version: u8,
    length: u64,
    kind: u8,
}
```

The compiler then suggests no other order, and the tools show that the order is fixed. The
compiler also suggests nothing for these structs:

* a `#[reflect]` struct, because programs see its fields in their order;
* a `#[simd]` struct;
* a generic struct whose layout depends on a parameter;
* a struct that an `extern` or `#[export]` function of its package takes or returns, because
  C code declares the same fields in the same order.

### Large enum variants

Every value of an enum has room for its largest variant, so
one large variant makes them all large:

```text
warning[large-enum-variant]: variant `Frame` of enum `Message` needs 260 bytes and the next largest 32, so every `Message` takes 264 bytes; put its large fields in a `Box`
```

The compiler warns when the largest variant needs 200 bytes more than the next largest. It
does not warn about a `#[copy]` enum, which cannot hold a `Box`.

The two warnings have the codes `avoidable-padding` and `large-enum-variant`. You can turn
them off with [`#[allow]` or `[lints]`](tests-and-docs.md#warnings).

## Budgets

`ebe inspect check` can limit the size of types, so that CI fails when a change makes one
too large. Set the limits in `ebe.toml`:

```toml
[inspect.rules]
max_avoidable_padding = 0

[[inspect.rules.size]]
type = "Particle"
max = 40
reason = "the simulation keeps a million of them"
```

* `max_avoidable_padding` is the largest number of bytes that a better field order may save
  in any struct of the project. Structs whose order is fixed are not checked.
* Each `[[inspect.rules.size]]` limits the size of a type to `max` bytes. `type` is a name
  (`Particle`), a path or a pattern of paths (`game::Particle`, `game::*`), or a type
  expression (`Option<Box<Node>>`). A type that is not found is reported too.

```text
  [max_avoidable_padding(0)] `root::Particle` has 8 bytes of padding that another field order avoids (limit 0): as `pos, mass, id, alive, kind` it takes 40 bytes instead of 48 (src/main.ebe:1)
  [size(Particle <= 40)] `root::Particle` takes 48 bytes (limit 40); with its fields as `pos, mass, id, alive, kind` it takes 40: the simulation keeps a million of them (src/main.ebe:1)
```

These are rule violations like the others of
[`ebe inspect check`](../daemon-and-architecture/inspect.md#checking-rules). They also
appear in its JSON, in the MCP tool `inspect_check`, and among the new violations of
`ebe inspect diff`.
