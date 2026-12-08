# basisu

KTX2 textures for Ebe: the container is read in Ebe, and the
[Basis Universal](https://github.com/BinomialLLC/basis_universal) data in it (ETC1S or
UASTC, as glTF's `KHR_texture_basisu` uses) is transcoded by Basis Universal's own
transcoder to whichever block format the GPU reads. One file serves every GPU.

```ebe
use basisu::{Ktx2, Target};

let file = Ktx2::parse(bytes.as_slice())?;
let (width, height) = file.level_size(0);
if file.is_basis() {
    let blocks = file.transcode(0, 0, 0, Target::Bc7)?;   // or Astc4x4, Etc2Rgba, Rgba32
} else {
    let texels = file.image(0, 0, 0)?;                   // as stored, in `vk_format`
}
```

- `Ktx2::parse` reads the sizes, layers, faces, levels, Vulkan format, supercompression and
  the colour model and transfer function of the data format descriptor.
- `transcode(level, layer, face, target)` turns one image of Basis data into BC7, BC3,
  BC1, BC4, BC5, ASTC 4×4, ETC2 or plain RGBA texels.
- `image(level, layer, face)` gives other data as stored, Zstandard-decompressed when the
  file is supercompressed.

`ebegine::assets::texture_from_ktx2` makes a GPU texture of a file, picking the target by
`Caps` (BC7, then ASTC, then ETC2, then RGBA8). `Model` reads glTF textures of
`KHR_texture_basisu`, and `Source::texture` reads `.ktx2` files.

## What is in it

`native/basis_universal` is the transcoder of Basis Universal 1.16 (Apache-2.0), copied from
the copy the `basis-universal-sys` 0.3.1 crate carries, with the `zstd.h` it includes;
supercompressed data is decompressed by `vendor/zstd`, which the package depends on. There
is no encoder, and PVRTC, ATC and FXT1 support is compiled out. `native/shim/shim.cpp` is a
small C API over `basist::ktx2_transcoder`, and `src/sys` declares it.

`testdata/` holds a picture of 32 by 32, encoded as ETC1S and as UASTC + Zstandard by the
`basisu` tool of the same version. The tests are in `tests/ebegine/src/ktx2` and
`tests/ebegine/src/render/ktx2_test.ebe`, because a package that imports itself by name is
tested from a project that depends on it.

Not read: ZLIB supercompression, 3D textures, and key/value data.
