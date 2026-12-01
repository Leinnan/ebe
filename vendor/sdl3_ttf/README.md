# SDL_ttf for Ebe

[SDL_ttf](https://github.com/libsdl-org/SDL_ttf) 3.2.2 draws text in TrueType and OpenType
fonts, with [FreeType](https://freetype.org) 2.13.2. Both are built from the unmodified sources
in `native/` with the package, on top of [`vendor/sdl3`](../sdl3).

```toml
[dependencies]
sdl3 = { path = "../../vendor/sdl3" }
sdl3_ttf = { path = "../../vendor/sdl3_ttf" }
```

```rust
use sdl3_ttf;
use sdl3_ttf::{Font, Text, TextEngine};

sdl3_ttf::init()?;
let font = Font::open("assets/DroidSans.ttf", 18.0)?;
let engine = TextEngine::for_renderer(renderer)?;
let score = Text::new(engine, font, "Score: 0")?;
// each frame
score.set(format("Score: {}", points).as_str());
score.draw(10.0, 10.0);
// at the end: the texts, the engine, the fonts, then quit
score.destroy();
engine.destroy();
font.close();
sdl3_ttf::quit();
```

* `Font::open(path, points)` and `Font::from_bytes(bytes, points)` (the font keeps a copy).
  `set_size`, `set_style(STYLE_BOLD | STYLE_ITALIC)`, `set_outline`, `height`, `line_skip`,
  `ascent`, `descent`, `size_of(text)`.
* `TextEngine::for_renderer(renderer)` and `Text` lay text out once and draw it with the
  renderer as often as needed, caching the glyphs as textures: the way to draw text each
  frame. `set`, `set_color`, `set_wrap_width`, `size`, `draw(x, y)`.
* `render_blended(text, color)`, `render_blended_wrapped(text, color, width)` and
  `render_solid` draw into a new `sdl3::Surface`, for text that is drawn into images or made
  into a texture once.
* Sizes are in pixels of the target: on a high-density screen, open the font at its size
  times `window.display_scale()`.
* All of the C API is in `sdl3_ttf::sys` under the C names (the GPU text engine, glyph
  metrics, font fallbacks), and its constants in the package without `TTF_`.

## Without HarfBuzz

SDL_ttf is built without [HarfBuzz](https://harfbuzz.github.io): text is laid out by FreeType
alone, which suits Latin, Greek, Cyrillic and CJK scripts, kerns with a font's `kern` table
(not with OpenType's `GPOS` kerning, which many newer fonts use instead) and does not shape
Arabic or Indic scripts; `TTF_SetFontDirection` and `TTF_SetFontScript` have no effect. It is
also built without plutosvg, so the colour emoji of SVG fonts are not drawn. FreeType's
modules are those its own build compiles, with its ANSI file access and its bundled zlib.

The declarations in `src/sys/ffi.ebe` and `src/enums.ebe` are generated from
`native/api/sdl3_ttf_api.json`, as vendor/sdl3's are (see its `native/README.md`).

## The vendored libraries

* `native/SDL_ttf`: SDL_ttf 3.2.2 (libsdl-org/SDL_ttf, tag `release-3.2.2`), `include/` and
  `src/`, under the zlib licence (`LICENSE.txt`).
* `native/freetype`: FreeType 2.13.2 as SDL_ttf 3.2.2 pins it (libsdl-org/freetype, commit
  `9973564cfa63763a3e4ac67c09147899539b1e07`), `include/` and `src/`, under the FreeType
  License (`FTL.TXT`; FreeType may also be used under the GPL, see `LICENSE.TXT`). Programs
  that ship should credit the FreeType Project, as the FTL asks.
