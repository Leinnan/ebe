# Building, testing and installing Ebe and its editor extensions. `just` lists the recipes.
#
# The recipes ending in -llvm build the compiler with its LLVM backend. They need LLVM 22.1
# with its `llvm-config`: LLVM_SYS_221_PREFIX names its directory, and when that is unset
# they look where Homebrew and apt.llvm.org put it. They build into target/llvm-feature, so
# switching between them and the Cranelift-only recipes does not rebuild everything. An LLVM
# linked dynamically (conda's, for one) also needs an rpath in RUSTFLAGS, as in
# .github/workflows/compiler.yml.

set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

llvm_prefix := env("LLVM_SYS_221_PREFIX",
    if path_exists("/opt/homebrew/opt/llvm@22") == "true" { "/opt/homebrew/opt/llvm@22" }
    else if path_exists("/usr/local/opt/llvm@22") == "true" { "/usr/local/opt/llvm@22" }
    else if path_exists("/usr/lib/llvm-22") == "true" { "/usr/lib/llvm-22" }
    else { "" })
llvm_target := "target/llvm-feature"

# only builds with the llvm feature compile llvm-sys, the one reader of this variable
export LLVM_SYS_221_PREFIX := llvm_prefix

# packages built with cargo ([native.cargo], vendor/iroh) share one target directory, so that
# each test project does not build iroh anew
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

# There is no rustfmt recipe: the Rust code is formatted by hand.
# Run clippy as CI does
[group('build')]
lint:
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
# Arguments go to the test harness: `just test-vendor --skip opens_a_window`.
# Run the tests that build the vendored C libraries from source
[group('test')]
test-vendor *args:
    cargo test --no-fail-fast -p ebe-engine --test raylib --test imgui --test sdl3 --test libui --test gamekit --test box3d --test iroh -- --ignored {{args}}

# Arguments go to the test harness.
# Run the browser-target tests (needs EMSDK)
[group('test')]
test-web *args: llvm emsdk
    cargo test -p ebe --features llvm --target-dir {{llvm_target}} --test web -- --ignored {{args}}

# A smoke test, not a measurement: see benchmarks/README.md. Arguments go to ebe-bench:
# `just bench-quick --filter interp`. What each edit costs in work (files checked, objects
# compiled, links) is checked by `cargo test -p ebe-engine --test rebuild_work` instead.
# Time Ebe alone on the benchmark projects, once each
[group('test')]
bench-quick *args:
    cargo build --release -p ebe
    cargo run --release -p ebe-bench -- --quick --variants ebe-check,ebe-cranelift {{args}}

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

# Remove the `ebe` that `just install` or `just install-llvm` put in place
[group('install')]
uninstall:
    cargo uninstall ebe
