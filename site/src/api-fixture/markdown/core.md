# core

Package `core` of the core library.

The standard library: what every Ebe program can use without declaring a dependency.

- **Collections:** [Vec](core/struct.Vec.md).
- **Absence and failure:** [Option](core/enum.Option.md) and [Result](core/enum.Result.md).

## Structs

- [`Vec`](core/struct.Vec.md): A growable array.

## Enums

- [`Option`](core/enum.Option.md): A value that may be missing. See Result for one that says why.
- [`Result`](core/enum.Result.md): The value of something that worked, or why it did not.

## Traits

- [`Clone`](core/trait.Clone.md): A copy of a value that owns what the original owns. The compiler writes it for every type without a destructor.

## Primitive types

- [`str`](core/prim.str.md): Text: a run of UTF-8 bytes, which String owns and str views.
- [`usize`](core/prim.usize.md): The pointer-sized unsigned integer type.

## Functions

### `min`

```ebe
pub fn min<T: Ord>(a: T, b: T) -> T
```

The smaller of two values; `a` when they are equal.

Declared in `core/cmp.ebe` line 12.
