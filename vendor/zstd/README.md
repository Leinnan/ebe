# zstd for Ebe

[Zstandard](https://facebook.github.io/zstd/) 1.5.7, built from source with the package:
compression about as fast as LZ4 at low levels and close to xz at high ones, with
decompression fast at every level. KTX2 textures, game paks and many tools store their data
in zstd frames.

```toml
[dependencies]
zstd = { path = "../../vendor/zstd" }
```

```rust
use zstd;

let packed = zstd::compress(text.bytes(), zstd::DEFAULT_LEVEL)?;
let back = zstd::decompress(packed.as_slice(), 64 << 20)?;    // at most 64 MiB
```

- `compress(data, level)` and `decompress(data, limit)` work on whole buffers.
  `decompress_into(data, out)` fills a buffer whose size is known from elsewhere, as the
  levels of a KTX2 texture are.
- A `Compressor` and a `Decompressor` keep their context between buffers, which saves setting
  one up each time. A compressor can also add a checksum to each frame, or leave out the
  size.
- An `Encoder` compresses a stream given piece by piece into one frame (`write`, `take`,
  `finish`).
- `content_size(data)` says how much the frames hold, when they say so.

Decompressing always takes a limit, because a frame may claim to hold more than a program
wants to allocate. Frames that say how much they hold (all frames this package writes) are
read with one allocation; frames that do not (`zstd` reading from a pipe writes them) are
read a piece at a time. Several frames one after another read as what they hold, joined.
Frames written by the `zstd` command read here, and the other way round.

[`examples/squash`](examples/squash/main.ebe) compresses and decompresses files as
the `zstd` command does.

## What is built

The C library with its compressor and decompressor, on the calling thread. Left out: the
formats before v0.8 (`ZSTD_LEGACY_SUPPORT=0`), the dictionary builder, multithreaded
compression, and the x86-64 assembly of the Huffman decoder, whose C version gives the same
output. [native/README.md](native/README.md) says where the source comes from and how to
update it.
