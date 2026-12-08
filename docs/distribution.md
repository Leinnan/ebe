# Distribution: nightlies, releases and installs

How Ebe is built for users, what an install holds, and how to make a nightly. Everything a
release does is in `cargo xtask` (`crates/xtask`), so each step can be run and checked on
any machine; the GitHub workflows only call it.

## Channels

| Channel | What it is | Where it lives | `ebe --version` |
|---|---|---|---|
| nightly | A build of `main`, made by hand | `nightly-YYYY-MM-DD` releases; `nightly` names the latest | `ebe 0.1.0-nightly (3f2c1a9b0d4e 2026-12-05)` |
| stable | A tagged version `vX.Y.Z` | `vX.Y.Z` releases (`releases/latest`) | `ebe 0.1.0 (...)` |
| dev | Built from a checkout (`just install`) | `~/.cargo/bin` | `ebe 0.1.0 (...)` |

The install scripts install the latest nightly unless told otherwise:

```bash
curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh
```

```powershell
irm https://ebe.mevlyshkin.com/install.ps1 | iex
```

| Setting | Effect |
|---|---|
| `EBE_CHANNEL=stable` | the latest tagged release instead of the latest nightly |
| `EBE_VERSION=nightly-2026-12-05` | that nightly (or `EBE_VERSION=0.2.0`, that version) |
| `EBE_HOME=/some/dir` | install there instead of `~/.ebe` |
| `EBE_DIST_URL=...` | download the archive and `SHA256SUMS` from there (a mirror, or `file://` for a test) |
| `EBE_REPO=owner/name` | install from another GitHub repository |
| `EBE_NO_MODIFY_PATH=1` | `install.ps1` leaves the user's `PATH` alone |

Running the script again updates the install in place. `$EBE_HOME/git`, the cache of git
dependencies, is left alone. There is no `ebe self update`: run the script.

## What an install holds

The archive of a platform is the install itself, so an unpacked archive also works where it
is:

```text
~/.ebe/
  bin/ebe            the compiler, daemon, formatter, test runner and language server,
                     with Cranelift and LLVM 22 (X86, AArch64, WebAssembly) linked in
  vendor/<name>/     the packages `{ vendor = true }` dependencies take (raylib, SDL3,
                     Dear ImGui, Box3D, ebegine, wgpu, ...)
  LICENSES/          Ebe's licence, the notices of the Rust crates built in
                     (THIRD-PARTY-NOTICES.txt), LLVM's (llvm/), and VENDOR.md, the licences
                     of the libraries inside the vendor packages
  toolchain.json     channel, version, commit, date, target, LLVM version
  README.md  CHANGELOG.md
```

An `ebe` finds the vendor packages, in this order: `EBE_VENDOR` (an absolute path); the
`vendor/` of the checkout it was built from, for a build from a checkout that still exists;
`vendor/` next to its `bin/`, when `toolchain.json` is there too. `ebe doctor` says which.

The platforms are macOS on arm64 and x86-64 (macOS 11 or newer), Linux on x86-64 and arm64
(glibc 2.35 or newer, as Ubuntu 22.04) and Windows on x86-64. Ebe programs are still linked
with the system's C toolchain: `cc` on macOS and Linux, clang and the Visual Studio Build
Tools on Windows.

## Making a nightly

```bash
just nightly
```

That is `gh workflow run nightly.yml -f ref=main -f publish=true`; the Actions tab does the
same (Actions > Nightly > Run workflow). It takes the inputs:

- `ref`: the branch, tag or commit to build (`main`).
- `publish`: publish it, or only build and check it (`true`).
- `replace`: build today's nightly again when there is one already (`false`; without it a
  second run on one day fails before building).

The workflow (`.github/workflows/nightly.yml`) builds every platform with `build-dist.yml`,
which on each runner runs `cargo xtask dist` and installs the result with the install
script. Then it publishes:

1. the archives, `SHA256SUMS`, `nightly.json` and build provenance to a new release
   `nightly-YYYY-MM-DD`, a prerelease that is never marked latest;
2. moves the tag `nightly` to the commit and uploads `NIGHTLY` (the name of the dated
   release) and `nightly.json` to the `nightly` release, last, so an installer never mixes
   two nightlies;
3. deletes dated nightlies beyond the newest 14.

The repository setting "immutable releases" must stay off: the `nightly` release is
updated in place.

A tagged release (`release.yml`, on a tag `vX.Y.Z`) builds the same archives with the stable
channel.

## Building an archive locally

```bash
just dist --no-llvm          # Cranelift only, for a quick try
just dist --llvm "$PREFIX"   # with an LLVM built by `cargo xtask llvm build`
just dist --llvm-release toolchain-llvm-22.1
just dist-install            # install it into a scratch EBE_HOME, twice, and check it
```

`cargo xtask dist` (`just dist` adds `--channel nightly`) builds `ebe` with the `dist`
profile and `EBE_DIST=1` (no path of the checkout baked in), stages the layout above in
`target/xtask/dist/ebe-<target>/`, and checks it before packing:

- the shared libraries the executable loads are the system's only (no LLVM, zlib, zstd,
  libxml2 or C++ runtime), the oldest macOS it starts on is 11.0, the newest glibc symbol
  it needs is 2.35;
- the path of the checkout does not occur in it;
- the staged `ebe`, with `EBE_VENDOR` unset and a scratch `EBE_HOME`, prints its version,
  builds and runs a new project (with LLVM, also with `--backend llvm`, debug and
  `--release`), finds its vendor packages (`ebe doctor`), and builds a project with
  `zstd = { vendor = true }`, which compiles C.

It needs `cargo about` for the notices (`cargo install cargo-about --locked --features
cli`); `--allow-missing-notices` makes an archive without them, for a try only.
`--skip-smoke` skips the builds. On a Linux newer than Ubuntu 22.04 the binary needs a newer glibc and
the check fails; `--any-glibc` lets it through, for an archive to try on that machine.

Other commands: `cargo xtask checksums <dir>` (`SHA256SUMS`), `cargo xtask manifest <dir>
--tag <tag>` (`nightly.json`), `cargo xtask inspect <binary>` (what a binary loads),
`cargo xtask vendor-licenses` (the vendor index), `cargo xtask test-install [dir]`.

## The LLVM toolchain

A release links LLVM statically, from archives built once per LLVM version by the `LLVM
toolchain` workflow (`.github/workflows/llvm-toolchain.yml`, run by hand) and kept in the
release `toolchain-llvm-22.1` (a prerelease, never latest). `cargo xtask llvm build` builds
one for the machine it runs on: LLVM 22.1.4 from its git tag, the X86, AArch64 and
WebAssembly targets, static libraries only, without zlib, zstd, libxml2, libedit, libffi,
terminfo or the DIA SDK, with `llvm-config` and LLVM's licence, for macOS 11 and newer, with
the DLL C runtime on Windows; on Linux the static C++ runtime (`libstdc++.a`) goes in its
`lib/`, so that `ebe` does not need the machine's. It needs CMake, Ninja, git and a C++
compiler (and the Visual Studio developer environment on Windows), and takes from half an
hour to a few hours.

To move to another LLVM: change `VERSION` in `crates/xtask/src/llvm.rs` (and the `llvm-sys`
version and feature in `crates/ebe-codegen/Cargo.toml` with it), the release name in the
workflows (`toolchain-llvm-<series>`), run the workflow, then a nightly.

## Licences

Ebe is MIT OR Apache-2.0. `cargo xtask dist` writes `LICENSES/` of every archive and fails
when it cannot: a Rust crate under a licence not accepted in `packaging/about.toml`, or a
vendor package with native code and no licence file (packages with only Ebe's own C list
themselves in `FIRST_PARTY` in `crates/xtask/src/licenses.rs`).
