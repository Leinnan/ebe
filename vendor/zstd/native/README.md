# What vendor/zstd builds, and where it comes from

## `zstd`

`LICENSE`, `COPYING` and `lib/{common,compress,decompress}` with `lib/zstd.h` and
`lib/zstd_errors.h` of facebook/zstd at tag `v1.5.7`, as the `zstd-sys` crate
2.1.1+zstd.1.5.7 ships them, unmodified, except that
`lib/decompress/huf_decompress_amd64.S` is deleted: `ZSTD_DISABLE_ASM` picks its C twin,
which gives the same output and also builds for arm64 and the browser. Left out:
`lib/legacy` (formats before v0.8), `lib/dictBuilder`, `lib/deprecated` and everything
outside `lib/` (the command-line program, the tests, the documentation). zstd is dual
licensed, BSD (`LICENSE`) or GPLv2 (`COPYING`); this package uses it under the BSD licence.

`ebe.toml` compiles every `.c` file of the three directories. Without `ZSTD_MULTITHREAD`,
`pool.c`, `threading.c` and the threaded parts of `zstdmt_compress.c` build to nothing.
`src/ffi.ebe` declares the part of `zstd.h` that the package uses.

To update, replace `LICENSE`, `COPYING` and the files of `lib/` above with those of a newer
release (and delete `huf_decompress_amd64.S` again), add any new `.c` files to `ebe.toml`,
check `zstd.h` for changed signatures or parameter numbers, and change the version in
`ebe.toml`, both READMEs and the doc comments of `src/`.
