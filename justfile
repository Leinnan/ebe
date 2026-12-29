# Building, testing and installing Ebe and its editor extensions. `just` lists the recipes.
#
# The recipes ending in -llvm build the compiler with its LLVM backend. They need LLVM 22.1
# with its `llvm-config`: LLVM_SYS_221_PREFIX names its directory, and when that is unset
# they look where Homebrew and apt.llvm.org put it. They build into target/llvm-feature, so
# switching between them and the Cranelift-only recipes does not rebuild everything. An LLVM
# linked dynamically (conda's, for one) also needs an rpath in RUSTFLAGS, as in
# .github/workflows/ci.yml.

set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

llvm_prefix := env("LLVM_SYS_221_PREFIX",
    if path_exists("/opt/homebrew/opt/llvm@22") == "true" { "/opt/homebrew/opt/llvm@22" }
    else if path_exists("/usr/local/opt/llvm@22") == "true" { "/usr/local/opt/llvm@22" }
    else if path_exists("/usr/lib/llvm-22") == "true" { "/usr/lib/llvm-22" }
    else { "" })
llvm_target := "target/llvm-feature"

# only builds with the llvm feature compile llvm-sys, the one reader of this variable
export LLVM_SYS_221_PREFIX := llvm_prefix

# packages built with cargo ([native.cargo]: vendor/iroh, vendor/wgpu) share one target
# directory, so that each test project does not build them anew
export EBE_CARGO_TARGET_DIR := env("EBE_CARGO_TARGET_DIR", justfile_directory() / "target" / "iroh-cargo")

[private]
default:
    @just --list --unsorted

[private]
llvm:
    @echo "Using LLVM at {{ if llvm_prefix == "" { error('LLVM 22 was not found: install it (brew install llvm@22, or llvm-22-dev from apt.llvm.org), or set LLVM_SYS_221_PREFIX to the directory holding bin/llvm-config') } else { llvm_prefix } }}"

[private]
emsdk:
    @echo "Using the Emscripten SDK at {{ if env("EMSDK", "") == "" { error('set EMSDK to the Emscripten SDK, as in: EMSDK=~/emsdk just test-web') } else { env("EMSDK") } }}"

# Build the compiler; profile is dev (target/debug), release or dist
[group('build')]
build profile="dev":
    cargo build -p ebe --profile {{profile}}

# Build the compiler with the LLVM backend, in target/llvm-feature
[group('build')]
build-llvm profile="dev": llvm
    cargo build -p ebe --features llvm --profile {{profile}} --target-dir {{llvm_target}}

# Build both editor extensions
[group('build')]
build-extensions: build-vscode build-zed

# Package the VS Code extension as editors/vscode/ebe-<version>.vsix
[group('build')]
[working-directory('editors/vscode')]
build-vscode:
    npm ci
    npm run package

# Build editors/zed/extension.wasm (requires the wasm32-wasip2 Rust target)
[group('build')]
[working-directory('editors/zed')]
build-zed:
    cargo build --release --target wasm32-wasip2 --target-dir target
    cp target/wasm32-wasip2/release/zed_ebe.wasm extension.wasm

# Type-check every crate, tests included
[group('build')]
check:
    cargo check --workspace --all-targets

# Format the Rust code with the settings of rustfmt.toml
[group('build')]
fmt:
    cargo fmt --all

# Check the formatting and run clippy as CI does
[group('build')]
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings

# Run clippy over the LLVM backend's code too
[group('build')]
lint-llvm: llvm
    cargo clippy --workspace --all-targets --features ebe/llvm --target-dir {{llvm_target}} -- -D warnings

# Arguments go to cargo: `just test -p ebe-syntax`, `just test --test run -- generics`.
# Run the tests of every crate
[group('test')]
test *args:
    cargo test --no-fail-fast {{args}}

# They also compare LLVM's O0 and O3 output with Cranelift's. Arguments go to cargo; pick
# tests with `--test run` or `-- name`, as `-p` cannot be combined with the feature.
# Run the tests with the LLVM backend
[group('test')]
test-llvm *args: llvm
    cargo test --no-fail-fast --features ebe/llvm --target-dir {{llvm_target}} {{args}}

# Some open windows; on Linux they need the development packages listed in .github/workflows/ci.yml.
# iroh and wgpu are built with cargo (wgpu's build needs libclang), and wgpu's need a graphics adapter.
# Arguments go to the test harness: `just test-vendor --skip opens_a_window`.
# Run the tests that build the vendored C libraries from source
[group('test')]
test-vendor *args:
    cargo test --no-fail-fast -p ebe-engine --test raylib --test imgui --test sdl3 --test libui --test raven --test box3d --test iroh --test tracy --test wgpu --test ebegine -- --ignored {{args}}

# Arguments go to the test harness.
# Run the browser-target tests (needs EMSDK)
[group('test')]
test-web *args: llvm emsdk
    cargo test -p ebe --features llvm --target-dir {{llvm_target}} --test web -- --ignored {{args}}

# A plain program, a project's tests and the engine's examples as apps, with what
# `ebe bundle --export-project` writes built by Xcode. Arguments go to the test harness.
# Run the iOS tests in the simulator (needs Xcode; `rustup target add aarch64-apple-ios-sim aarch64-apple-ios`)
[group('test')]
test-ios *args: llvm
    cargo test -p ebe --features llvm --target-dir {{llvm_target}} --test mobile -- --ignored --test-threads=1 ios_ {{args}}

# The same on a connected Android device, or on a virtual one, which is started when none
# is up. EBE_TEST_GRADLE names a `gradle` to build the exported project with as well.
# Run the Android tests (needs the NDK and SDK; `rustup target add aarch64-linux-android`)
[group('test')]
test-android *args: llvm
    cargo test -p ebe --features llvm --target-dir {{llvm_target}} --test mobile -- --ignored --test-threads=1 android_ {{args}}

# A smoke test, not a measurement: see benchmarks/README.md. Arguments go to ebe-bench:
# `just bench-quick --filter interp`. What each edit costs in work (files checked, objects
# compiled, links) is checked by `cargo test -p ebe-engine --test rebuild_work` instead.
# Time Ebe alone on the benchmark projects, once each
[group('test')]
bench-quick *args:
    cargo build --release -p ebe
    cargo run --release -p ebe-bench -- --quick --variants ebe-check,ebe-cranelift {{args}}

# Check the website's text, guides and doc comments against STYLE.md
[group('test')]
[working-directory('site')]
prose *args:
    node scripts/prose-lint.mjs {{args}}

# Run what CI's main job runs: clippy, then the tests
[group('test')]
ci: lint test

# --locked: without it cargo install ignores Cargo.lock. The dist profile is what releases
# are built with (thin LTO, one codegen unit), slower to build.
# Install `ebe` into ~/.cargo/bin (or CARGO_INSTALL_ROOT)
[group('install')]
install profile="release":
    cargo install --locked --path crates/ebe --profile {{profile}}

# Both install recipes install the same `ebe`, so this replaces one installed by `just
# install`, and the other way round. Programs are still built with Cranelift unless
# `--backend llvm` asks for LLVM.
# Install `ebe` with the LLVM backend
[group('install')]
install-llvm profile="release": llvm
    cargo install --locked --path crates/ebe --features llvm --profile {{profile}} --target-dir {{llvm_target}}

# `cargo xtask dist`: build a release archive of this machine's target into
# target/xtask/dist, as the nightly workflow does on each platform. Pass `--no-llvm` for a
# Cranelift-only archive, or `--llvm <prefix>` / `--llvm-release <tag>` (docs/distribution.md).
# Build a release archive (compiler, vendor packages, licences)
[group('dist')]
dist *args:
    cargo xtask dist --channel nightly {{args}}

# Into a scratch EBE_HOME, twice: an install, then an update in place.
# Install the archive of `just dist` with packaging/install.sh and check it
[group('dist')]
dist-install:
    cargo xtask test-install

# Start the nightly workflow on GitHub (`gh` signed in; it builds `main` unless told otherwise)
[group('dist')]
nightly ref="main" publish="true":
    gh workflow run nightly.yml -f ref={{ref}} -f publish={{publish}}

# Remove the `ebe` that `just install` or `just install-llvm` put in place
[group('install')]
uninstall:
    cargo uninstall ebe
