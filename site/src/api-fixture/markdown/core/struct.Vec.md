# Struct `core::Vec`

In package [`core`](../core.md).

```ebe
#[reflect]
pub struct Vec<T> { /* private fields */ }
```

A growable array.

```ebe
let mut v = Vec::new();
v.push(1);
```

Declared in `core/vec.ebe` line 7.

## Methods

### `new`

```ebe
pub fn new() -> Vec<T>
```

An empty vector. It allocates nothing until the first element is added.

### `push`

```ebe
pub fn push(&mut self, value: T)
```

Add `value` at the end, growing when full.

### `len`

```ebe
pub fn len(&self) -> usize
```

The number of elements.

## Trait implementations

- `impl<T> Clone for Vec<T>` ([`Clone`](trait.Clone.md))
