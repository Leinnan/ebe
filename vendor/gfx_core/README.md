# gfx_core

The plain values graphics code passes between packages, so the renderer, the 2D batch and a
game agree on them without depending on each other:

- `Color`: an sRGB colour of four bytes, as colours are written and picked; `Color::linear()`
  gives the light a shader works in.
- `Rect`: an axis-aligned rectangle of floats, for 2D layout.
- `Image`: RGBA bytes in memory, decoded from PNG, JPEG and the other formats SDL_image reads
  (`Image::decode(bytes)`, so images can come from an archive), resized, flipped, edge-filled
  under transparent pixels, and saved with `save_png`.
- `Lerp`: blending of numbers, vectors, quaternions, transforms and colours.

Vectors, matrices and quaternions are `core::math3d`'s.

```toml
[dependencies]
gfx_core = { path = "../../vendor/gfx_core" }
```
