# texenc

Textures ready for the GPU: BC7 or BC5 blocks, or ASTC blocks for a phone's GPU, a full mip chain, KTX2
files with Zstandard supercompression. Images are RGBA, four bytes a texel, rows from the top.

- `encode_bc7(width, height, rgba, quality)`: Basis Universal's bc7f encoder (portable C++,
  no ISPC), five `Quality` steps from mode 6 alone to its full searches. `decode_bc7` turns
  blocks back into texels with the transcoder's BC7 unpacker.
- `encode_bc5` (red and green, for tangent-space normals), `encode_bc4` (one channel), in
  Ebe: the best of several endpoint pairs, refined by least squares, and the six-value
  palette with 0 and 255. `decode_bc5`, `decode_bc4`.
- `encode_astc(width, height, rgba, srgb, quality)`: Arm's astcenc, blocks of 4 by 4 (8 bits
  a texel, as BC7), for the GPUs of phones, which read no BC format. `Quality`'s five steps
  are astcenc's `fastest`, `fast`, `medium`, `thorough` and `exhaustive`; a level is split
  over the machine's cores, and its blocks are the same on every machine. `decode_astc`.
- `mip_chain(width, height, rgba, kind)`: every level down to 1 by 1, 2 by 2 box filtered as
  `MipKind` asks: `Linear`; `Srgb` (in linear light, weighted by alpha); `Normal` (unit
  vectors averaged and renormalized); `Coverage(cutoff)` (as `Srgb`, each level's alpha scaled
  so as many texels pass the alpha test as in the first).
- `ktx2_of(format, width, height, levels, zstd)`: a KTX2 file of encoded levels, with its
  data format descriptor, a `KTXwriter` key and the levels smallest first, each
  supercompressed at a Zstandard level or stored on 16-byte boundaries.
- `encode_ktx2(width, height, rgba, &options)`: all of it; `Options::color()` (BC7 sRGB),
  `Options::data()` (BC7), `Options::normal()` (BC5), `Options::color_astc()` (ASTC sRGB)
  and `Options::data_astc()` (ASTC), each at `Quality::Slow` and Zstandard 19, `.with_mips`, `.with_quality`, `.with_zstd`.
- `png_of(width, height, rgba, level)`: a PNG file in Ebe (each row's best filter, deflated
  with `core::compress`), for tools that write bytes without SDL; `gfx_core::Image::save_png`
  writes a file through SDL_image.

```ebe
let picture = gfx_core::Image::decode(fs::read("albedo.png")?.as_slice())?;
let file = texenc::encode_ktx2(picture.width as u32, picture.height as u32, picture.pixels.as_slice(), &Options::color())?;
fs::write("albedo.ktx2", file.as_slice())?;
```

The files read back with `basisu::Ktx2` and load with `ebegine::assets::texture_from_ktx2`
(tests in tests/ebegine_extras/src/textures). `examples/bake` is a command line
tool over it.

On an Apple M5 Max a 1024 by 1024 picture takes about 0.36 s for its BC7 blocks, 0.5 s for
its mips and 0.8 s for Zstandard at level 19 (a release build); BC5 takes about 1 s. A busy
2048 by 2048 picture takes 3.7 s in all as ASTC at `Quality::Slow` and 1.5 s at
`Quality::Default`, 0.26 dB apart (51.95 and 51.69 dB; BC7 at `Slow`: 1.4 s, 49.79 dB).

## Native code

`native/bc7f` is the transcoder of Basis Universal 2.5 (BinomialLLC/basis_universal,
Apache-2.0) as the ctt-bc7f 0.6.0 crate carries it, unchanged. `native/shim/bc7f.cpp`
compiles it as one unit with its `basist`, `basisu` and `astc_helpers` namespaces renamed,
so a program also linking `vendor/basisu` (Basis Universal 1.16's transcoder) has one of
each. The formats it transcodes to are switched off.

`native/astcenc` is the library of Arm's astcenc (ARM-software/astc-encoder, Apache-2.0) as
the ctt-astcenc 0.6.0 crate carries it, unchanged; `native/shim/astc.cpp` puts a C interface
of two functions over it, keeps the last context made and runs a level on several threads.
It is built for the instruction set the compiler targets (NEON on arm64, SSE2 on x86-64) and
with astcenc's invariance on, so the blocks do not depend on the machine.

```toml
[dependencies]
texenc = { path = "../../vendor/texenc" }
```
