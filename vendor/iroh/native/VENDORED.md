# Vendored iroh-c-ffi

`iroh-c-ffi/` is iroh's C library, version 0.101.0:

- repository: https://github.com/n0-computer/iroh-c-ffi
- tag `v0.101.0`, commit `e49b57881af2b5bc787f00bec7982de94d0e7394` (2026-06-15)
- locks `iroh` 1.6.0 (lockfile refreshed 2026-12-05; upstream tag locked 1.0.0)

Copied: `Cargo.toml`, `Cargo.lock`, `src/`, `irohnet.h`, `README.md`, `LICENSE-MIT`,
`LICENSE-APACHE`. Left out: the C examples, CI files, `Makefile`, `deny.toml`.

One change, to the build only: `Cargo.toml` ends with an empty `[workspace]` table, so that
cargo builds the crate on its own and not as a member of a workspace in a directory above it
(Ebe's own repository is one). The Rust sources and the header are as released; the package's
API is what the header offers (see the package's README for what that leaves out).

## Updating

1. Clone the new tag and copy the files listed above over `iroh-c-ffi/`, keeping the
   `[workspace]` table at the end of `Cargo.toml`.
2. Compare the new `irohnet.h` with the old one and bring `src/sys/sys.ebe` up to date:
   `cargo test -p ebe-engine --test iroh` checks that every function of the header is
   declared, and `cargo test -p ebe-engine --test iroh -- --ignored` that the structs are laid
   out as in C (it builds the library).
3. Update the version and commit in `ebe.toml` and here.
