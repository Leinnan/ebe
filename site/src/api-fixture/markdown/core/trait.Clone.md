# Trait `core::Clone`

In package [`core`](../core.md).

```ebe
pub trait Clone {
    fn clone(&self) -> Self;
}
```

A copy of a value that owns what the original owns. The compiler writes it for every type without a destructor.

Declared in `core/traits.ebe` line 40.

## Methods

### `clone`

```ebe
fn clone(&self) -> Self
```

The copy.

## Implementors

- `impl<T> Clone for Vec<T>` ([`Vec`](struct.Vec.md))
