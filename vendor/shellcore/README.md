# shellcore

One application core in Ebe for Swift (iOS and macOS), Kotlin (Android) and C# (Windows) apps.
The core holds the state and the rules. It receives events and returns effects, which are
requests for work such as HTTP. A native app draws the view and performs the effects.
[docs/shellcore.md](../../docs/shellcore.md) is the guide.

```toml
[dependencies]
shellcore = { vendor = true }

[lib]
kind = ["dynamic", "static"]
name = "my_app"
header = "../../vendor/shellcore/native/shellcore.h"
```

## Layout

| Path | Contents |
| --- | --- |
| `src/app/` | `App`, `Command`, `Operation`, `Registry` and `Handlers` |
| `src/runtime/` | request IDs, tags and recordings, shared by the C interface and the tests |
| `src/bridge/` | the C interface and recovery from a panic |
| `src/middleware/` | the threads that run core-side handlers |
| `src/delta/` | view deltas and keyed lists (`#[bridge(key = "...")]`) |
| `src/http/`, `sse/`, `kv/`, `time/`, `random/`, `log/`, `render/` | built-in operations |
| `src/schema/` | the fingerprint that rejects stale bindings |
| `src/testing/` | `AppTester` and `replay` |
| `src/bindgen/` | the Swift, Kotlin and C# generators |
| `native/` | `shellcore.h`, `shim.c` and the Android `jni.c` |
| `runtime/` | the Swift, Kotlin and C# code that the generators copy into an app |

## Examples

- [`examples/feed_reader/`](../../examples/feed_reader/) is a complete app for macOS, iOS,
  Android and Windows with a local server.
- [`examples/notes_core/`](../../examples/notes_core/) is a small app whose console programs
  check the C, Swift, Kotlin and C# bindings.

## Tests

```sh
ebe test
```

The host languages are tested by `cargo test -p ebe --test shells` in the repository root.
