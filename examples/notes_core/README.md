# `notes_core` example

Synthetic notes and feed proof app for `vendor/shellcore`. It exercises HTTP requests, the
core-side `kv` storage and timers, a server-sent event stream, three effects that the app
implements itself (one answered once, one answered many times and one not answered), a keyed view
list (`#[bridge(key = "id")]`) and recovery from a panic.

## Building

From `examples/notes_core/`:

```sh
ebe build --backend llvm --release
ebe run --bin bindgen -- \
  --swift shells/apple/generated \
  --kotlin shells/android/generated \
  --csharp shells/windows/generated
```

Add `--fixtures` to also write a check that each host reads and writes the same bytes as Ebe.

Bundling for iOS simulator and Android:

```sh
ebe bundle --target ios-sim --backend llvm --release
ebe bundle --target android --backend llvm --release
```

Outputs land in `.ebe/bundle/ios-sim/release/notes_core.xcframework` and
`.ebe/bundle/android/release/jniLibs/arm64-v8a/libnotes_core.so`.

## 10,000-row benchmark

Run:

```sh
ebe run --bin bench --release --backend llvm
```

Recorded on macOS arm64 (LLVM release). The first line holds the times, and the second the
size of the two view deltas that the shell receives:

```text
10k rows: seed=1.51ms view1=0.38ms diff1=3.00ms update_one=0.005ms view2=0.32ms diff2=3.56ms
sizes: first=636779 edit=59702 bytes
```

## Harnesses

Each harness drives the core through one host language:

- `shells/c_harness.c`: the C ABI, linked against `libnotes_core`.
- `shells/apple/main.swift`: the generated `NotesCore.swift`.
- `shells/android/Main.kt`: the generated `NotesCore.kt` over JNI
  (`vendor/shellcore/native/jni.c`).
- `shells/windows/Program.cs`: the generated `NotesCore.cs` over P/Invoke.

The Swift, Kotlin and C# harnesses take the base URL of a feed server as their argument. The test
`crates/ebe/tests/shells.rs` starts that server, generates the bindings, and compiles and runs
every harness whose compiler is installed:

```sh
cargo test -p ebe --test shells
```

The generated files are not committed.
