# Example `window`

An example of the library `raylib`. Run it with `cd ../../vendor/raylib && ebe run --example window`.

Opens a window with [init_window](../raylib.md) and clears it to a [Color](struct.Color.md).

## `examples/window.ebe`

```ebe
use raylib::{Color, init_window};

fn main() {
    init_window(800, 450, "window");
    println("open");
}
```

## Output

```text
open
```
