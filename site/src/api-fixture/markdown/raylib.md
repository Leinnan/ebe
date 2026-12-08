# raylib

Package `raylib` of the library `raylib` 6.2.0. Import it with `use raylib;`.

raylib 6.2, a library for games and graphics programs. Open a window with [init_window](raylib.md) and draw in [Color](raylib/struct.Color.md).

## Examples

- [`window`](raylib/example.window.md): Opens a window with init_window and clears it to a Color. Run it with `cd ../../vendor/raylib && ebe run --example window`.

## Structs

- [`Color`](raylib/struct.Color.md): A colour with its opacity, a byte each.

## Functions

### `init_window`

```ebe
pub fn init_window(width: i32, height: i32, title: str)
```

Open the window and its OpenGL context.

Declared in `raylib/window.ebe` line 10.

## Generated bindings

The C library's own functions and constants, under their C names. Prefer the safe API above where it covers what you need.

- `pub fn InitWindow(width: i32, height: i32, title: *u8)`: Initialize window and OpenGL context.
- `pub const KEY_SPACE: i32 = 32`: Key: Space
