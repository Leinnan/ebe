# Distribution: nightlies, releases and installs

This page describes Ebe's release channels, the install script and what an install
contains. The second half is for maintainers. It shows how a nightly, a local archive and
the LLVM toolchain are built.

## Installing Ebe

### Channels

| Channel | What it is | Where it is published | `ebe --version` |
|---|---|---|---|
| nightly | A build of `main`, started by hand | `nightly-YYYY-MM-DD` releases. The release `nightly` names the latest. | `ebe 0.1.0-nightly (3f2c1a9b0d4e 2026-12-05)` |
| stable | A tagged version `vX.Y.Z` | `vX.Y.Z` releases (`releases/latest`) | `ebe 0.1.0 (...)` |
| dev | Built from a checkout (`just install`) | `~/.cargo/bin` | `ebe 0.1.0 (...)` |

### The install script

By default, the install scripts install the latest nightly:

```bash
curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh
```

```powershell
irm https://ebe.mevlyshkin.com/install.ps1 | iex
```

These environment variables change what the scripts do:

| Variable | Effect | Default |
|---|---|---|
| `EBE_CHANNEL=stable` | Installs the latest tagged release instead of the latest nightly. | `nightly` |
| `EBE_VERSION=nightly-2026-12-05` | Installs that nightly. `EBE_VERSION=0.2.0` installs that version. | the latest release of the channel |
| `EBE_HOME=/some/dir` | Installs into that directory. | `~/.ebe` |
| `EBE_DIST_URL=...` | Downloads the archive and `SHA256SUMS` from there: a mirror, or a `file://` URL for a test. | the GitHub release |
| `EBE_REPO=owner/name` | Installs from another GitHub repository. | `Leinnan/ebe` |
| `EBE_NO_MODIFY_PATH=1` | Stops `install.ps1` from changing the user's `PATH`. | `install.ps1` adds Ebe to `PATH` |

Run the script again to update an install in place. The update leaves `$EBE_HOME/git`,
the cache of Git dependencies, alone. There is no `ebe self update` command.

### What an install contains

The archive for a platform is the install itself, so an unpacked archive also works where
it is:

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

### How `ebe` finds the vendor packages

`ebe` looks for the vendor packages in these places, in this order, and uses the first one
it finds:

1. The directory named by `EBE_VENDOR`, which must be an absolute path.
2. The `vendor/` directory of the checkout that `ebe` was built from, if `ebe` was built
   from a checkout and that checkout still exists.
3. The `vendor/` directory next to `ebe`'s `bin/` directory, if `toolchain.json` is there
   too.

`ebe doctor` reports which of these it uses.

### Supported platforms

| System | Architectures | Oldest version |
|---|---|---|
| macOS | arm64, x86-64 | macOS 11 |
| Linux | x86-64, arm64 | glibc 2.35, as in Ubuntu 22.04 |
| Windows | x86-64 | |

Ebe programs are still linked with the system's C toolchain: `cc` on macOS and Linux, and
clang with the Visual Studio Build Tools on Windows.

## Release process for maintainers

Everything a release does is in `cargo xtask` (`crates/xtask`), so each step can be run
and checked on any machine. The GitHub workflows only call it.

### Making a nightly

```bash
just nightly
```

`just nightly` runs `gh workflow run nightly.yml -f ref=main -f publish=true`. The Actions
tab does the same (Actions > Nightly > Run workflow). The workflow takes these inputs:

| Input | Meaning | Default |
|---|---|---|
| `ref` | The branch, tag or commit to build. | `main` |
| `publish` | Whether to publish the build. With `false`, the workflow only builds and checks it. | `true` |
| `replace` | Whether to build today's nightly again when one exists. Without it, a second run on the same day fails before building. | `false` |

The workflow (`.github/workflows/nightly.yml`) builds every platform with
`build-dist.yml`. On each runner, `build-dist.yml` runs `cargo xtask dist` and installs the
result with the install script. Then the workflow takes these steps:

1. It publishes the archives, `SHA256SUMS`, `nightly.json` and build provenance to a new
   release `nightly-YYYY-MM-DD`. This release is a prerelease and is never marked latest.
2. It moves the tag `nightly` to the commit. It uploads `NIGHTLY` (the name of the dated
   release) and `nightly.json` to the `nightly` release. This step comes last, so an
   installer never mixes files from two nightlies.
3. It deletes the dated nightlies older than the newest 14.

The repository setting "immutable releases" must stay off, because the workflow updates
the `nightly` release in place.

A tagged release (`release.yml`, started by a tag `vX.Y.Z`) builds the same archives with
the stable channel.

### Building an archive locally

```bash
just dist --no-llvm          # Cranelift only, for a quick try
just dist --llvm "$PREFIX"   # with an LLVM built by `cargo xtask llvm build`
just dist --llvm-release toolchain-llvm-22.1
just dist-install            # install it into a scratch EBE_HOME, twice, and check it
```

`cargo xtask dist` builds `ebe` with the `dist` profile and `EBE_DIST=1`, which keeps the
path of the checkout out of the binary. `just dist` adds `--channel nightly`. The command
stages the layout above in `target/xtask/dist/ebe-<target>/` and checks it before packing:

- The executable loads only the system's shared libraries: no LLVM, zlib, zstd, libxml2 or
  C++ runtime.
- The executable starts on macOS 11.0 and later, and needs no glibc symbol newer than 2.35.
- The path of the checkout does not occur in the executable.
- The staged `ebe` runs with `EBE_VENDOR` unset and a scratch `EBE_HOME`. It prints its
  version and builds and runs a new project. With LLVM, it also builds the project with
  `--backend llvm`, in debug and with `--release`. It finds its vendor packages
  (`ebe doctor`). It builds a project with `zstd = { vendor = true }`, which compiles C.

`cargo xtask dist` needs `cargo about` for the notices
(`cargo install cargo-about --locked --features cli`). These options relax the checks:

- `--allow-missing-notices` makes an archive without the notices, for a try only.
- `--skip-smoke` skips the builds of test projects.
- `--any-glibc` lets the glibc check pass. On a Linux newer than Ubuntu 22.04, the binary
  needs a newer glibc and the check fails. Use this option for an archive to try on that
  machine.

Other commands:

| Command | Effect |
|---|---|
| `cargo xtask checksums <dir>` | Writes `SHA256SUMS` of the archives in a directory. |
| `cargo xtask manifest <dir> --tag <tag>` | Writes `nightly.json` of the archives in a directory, after `checksums`. |
| `cargo xtask inspect <binary>` | Checks which shared libraries a built `ebe` loads and which systems it runs on. |
| `cargo xtask vendor-licenses` | Writes `LICENSES/VENDOR.md`, the index of the vendor packages' licenses, to standard output. |
| `cargo xtask test-install [dir]` | Installs the archive in a directory with the install script into a scratch `EBE_HOME` twice (an install, then an update), and checks the result. |

### The LLVM toolchain

A release links LLVM statically. The static archives are built once per LLVM version by
the `LLVM toolchain` workflow (`.github/workflows/llvm-toolchain.yml`, started by hand).
They are kept in the release `toolchain-llvm-22.1`, a prerelease that is never marked
latest.

`cargo xtask llvm build` builds the archives for the machine it runs on. The build has
these properties:

- It builds LLVM 22.1.4 from its Git tag, with the X86, AArch64 and WebAssembly targets.
- It makes static libraries only.
- It leaves out zlib, zstd, libxml2, libedit, libffi, terminfo and the DIA SDK.
- It includes `llvm-config` and LLVM's license.
- It targets macOS 11 and newer, and uses the DLL C runtime on Windows.
- On Linux, it puts the static C++ runtime (`libstdc++.a`) in its `lib/`, so that `ebe`
  does not need the machine's C++ runtime.

The build needs CMake, Ninja, Git and a C++ compiler, and on Windows the Visual Studio
developer environment. It takes from half an hour to a few hours.

To move to another LLVM version:

1. Change `VERSION` in `crates/xtask/src/llvm.rs`, and the `llvm-sys` version and feature
   in `crates/ebe-codegen/Cargo.toml` with it.
2. Change the release name in the workflows (`toolchain-llvm-<series>`).
3. Run the `LLVM toolchain` workflow, then a nightly.

### Licenses

Ebe is licensed under MIT OR Apache-2.0. `cargo xtask dist` writes the `LICENSES/`
directory of every archive. It fails when it cannot, in two cases:

- A Rust crate uses a license that `packaging/about.toml` does not accept.
- A vendor package has native code and no license file. Packages whose only C code is
  Ebe's own list themselves in `FIRST_PARTY` in `crates/xtask/src/licenses.rs`.
