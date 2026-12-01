# SDL_image for Ebe

[SDL_image](https://github.com/libsdl-org/SDL_image) 3.4.8 loads images into SDL surfaces and
textures, and saves them. It is built from the unmodified sources in `native/SDL_image` with
the package, on top of [`vendor/sdl3`](../sdl3).

```toml
[dependencies]
sdl3 = { path = "../../vendor/sdl3" }
sdl3_image = { path = "../../vendor/sdl3_image" }
```

```rust
let sprite = sdl3_image::load_texture(renderer, "assets/hero.png")?;
renderer.texture(sprite, None, Some(FRect::new(10.0, 10.0, 64.0, 64.0)));

let shot = renderer.read_pixels(None)?;
sdl3_image::save_png(shot, "screenshot.png")?;
shot.destroy();
```

* `load(path)` gives a `sdl3::Surface`, `load_texture(renderer, path)` a `sdl3::Texture`;
  `load_from_bytes` and `load_texture_from_bytes` take a file's bytes already in memory.
  The format is found from the contents.
* `save_png(surface, path)` and `save_jpg(surface, path, quality)`.
* All of the C API is in `sdl3_image::sys` under the C names (animations, the GPU, saving
  other formats), and its constants in the package without `IMG_` (`sdl3_image::DECODER_STATUS_OK`).

## Formats

Read: PNG and JPEG (through SDL_image's bundled stb_image), BMP, GIF (and animated GIF), QOI,
SVG, TGA, PNM, PCX, LBM, XCF, XPM, XV and ANI cursors. Written: PNG, JPEG, BMP, GIF, TGA and
ANI. AVIF, JPEG XL, TIFF and WebP need libraries of their own and are left out, and so are
the image frameworks of macOS and Windows, so that every system reads images alike.
`ebe.toml` lists what SDL_image's CMake build compiles with these choices.

The declarations in `src/sys/ffi.ebe` and `src/enums.ebe` are generated from
`native/api/sdl3_image_api.json`, as vendor/sdl3's are (see its `native/README.md`).
SDL_image is under the zlib licence (`native/SDL_image/LICENSE.txt`).
