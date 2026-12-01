# Enum `core::Option`

In package [`core`](../core.md).

```ebe
pub enum Option<T> {
    None,
    Some(T),
}
```

A value that may be missing. See [Result](enum.Result.md) for one that says why.

Declared in `core/option.ebe` line 5.

## Variants

### `None`

```ebe
None
```

Nothing.

### `Some`

```ebe
Some(T)
```

A value.
