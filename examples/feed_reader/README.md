# `feed_reader` example

A feed reader whose logic is one Ebe core behind three native user interfaces: SwiftUI (macOS and
iOS), Jetpack Compose (Android) and WinUI 3 (Windows). The core is a `vendor/shellcore` app. It
receives events, changes its model, returns effects and computes the view. A shell (the native
app) draws the view and performs the effects. A local server, also written in Ebe, serves
synthetic feeds.

## What it shows

| Feature of the app | Part of `shellcore` | Source in `src/reader` |
|---|---|---|
| Feed list, article list and article | keyed view lists, navigation state in the core | `reader.ebe` |
| Refresh, errors and retry | typed HTTP, closures that keep their context | `feeds/`, `article/` |
| Offline copy, read and starred marks | the `kv` storage, `App::start` | `feeds/`, `shared/` |
| Search while typing | a debounce timer and tagged cancellation | `search/` |
| New articles appear while the app runs | a server-sent event stream | `feeds/` |
| Delete with five seconds to undo | a timer that can be canceled | `feeds/` |
| Share an article | an effect that the shell implements | `article/`, `shared/` |
| Word count and first sentence | an effect that a handler in the core implements | `reader.ebe` |
| Crash the core and export recordings | recovery after a panic, replay | `reader.ebe` |

Each folder under `src/reader` has its own events, model and `update` function. `reader.ebe`
composes them with `Command::map_event`.

## Running the server and the tests

Run every command from `examples/feed_reader/`.

```sh
ebe run --bin server -- --port 8737
ebe test
```

The server publishes a new article every five seconds (`--every` changes the interval). It listens
on `127.0.0.1`. Pass `--host 0.0.0.0` to reach it from a phone on the same network, then set the
server address in the app. A request with `fail=1` in its query fails with status 503, which the
"Make requests fail" item of the debug menu uses.

The tests in `src/reader/reader_test.ebe` run the core without a shell. They answer each effect
in the test, and one of them replays a recorded session.

## Building the apps

The bindings in `shells/*/generated/` are generated code and are not committed. Generate them
before you build a shell, and again after you change a type of the core.

```sh
ebe run --bin bindgen -- \
  --swift shells/apple/generated \
  --kotlin shells/android/generated --compose \
  --csharp shells/windows/generated
```

The app sends a default server address when it starts. The core uses the address that the user
set earlier, if there is one.

### macOS and iOS

You need Xcode and [XcodeGen](https://github.com/yonaskolb/XcodeGen). The two `bundle` commands
add their slices to one xcframework.

```sh
ebe bundle --backend llvm --release
ebe bundle --target ios-sim --backend llvm --release
cd shells/apple
xcodegen
open FeedReader.xcodeproj
```

The environment variable `READER_SERVER` changes the default address. Add
`ebe bundle --target ios --backend llvm --release` and a signing team to run on a device.
The macOS slice targets the macOS version of the machine that builds it.

### Android

You need the Android SDK with API 37, the NDK, and Gradle 9.9 or Android Studio.

```sh
ebe bundle --target android --backend llvm --release
cd shells/android
gradle :app:installDebug
```

The default address is `10.0.2.2:8737`, which is the host machine as an emulator sees it. To
start the app with another address:

```sh
adb shell am start -n dev.ebe.example.feedreader/.MainActivity -e server http://192.0.2.1:8737
```

### Windows

You need the .NET 8 SDK. Run these commands on Windows.

```sh
ebe bundle --backend llvm --release
cd shells/windows/FeedReader
dotnet run -c Release
```

The environment variable `READER_SERVER` changes the default address.

## Recordings

The debug menu saves the current recording, or the recording that ended in the last panic.
`shellcore::testing::replay` runs a recording against the same core, so a failure that a user saw
happens again in a test.

## 10,000-row benchmark

```sh
ebe run --bin bench --release --backend llvm
```

The benchmark loads 10,000 articles, computes the view and its delta (the changes that the shell
receives), then stars one article and computes both again. Recorded on macOS arm64 (LLVM
release):

```text
first view: view=0.31ms delta=3.95ms size=757657 bytes
one star: view=0.29ms delta=4.74ms size=59713 bytes
```

Most of the second delta is the list of the 10,000 row keys, which every keyed list update
carries.
