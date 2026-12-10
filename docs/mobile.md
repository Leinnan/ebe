# Building for iPhone and Android

`--target` on `ebe build`, `check`, `run`, `test` and `bundle` names a phone to build for:

| `--target` | Builds for | Runs on |
|---|---|---|
| `ios-sim` | `aarch64-apple-ios-sim` | the iOS simulator of this Mac |
| `ios` | `aarch64-apple-ios` | an iPhone or iPad |
| `android` | `aarch64-linux-android` | an Android phone, or the emulator on an Apple-silicon Mac or an arm64 machine |

The oldest systems are iOS 16 and Android 9 (API 28), both on arm64. A phone build uses the
LLVM backend whatever `--backend` says, does not go through the daemon, and keeps its files
apart from the desktop's, in `.ebe/target/<triple>/<profile>/`.

```sh
ebe run --target ios-sim             # in the simulator
ebe run --target android             # on the phone that is plugged in, or the emulator
ebe run --target ios                 # on the iPhone that is paired with Xcode
ebe test --target ios-sim            # the project's tests, in the simulator
ebe bundle --target android          # .ebe/bundle/android/dev/<Name>.apk
```

## What it takes

- An `ebe` with the LLVM backend: a nightly, which has it built in, or one built from
  source with `--features llvm` (see [Getting Started](getting-started.md)).
- For iOS, a Mac with Xcode, which has the iOS SDK, the simulator, `codesign` and
  `devicectl`.
- For Android, the NDK (the newest under `$ANDROID_HOME/ndk`, or the one
  `ANDROID_NDK_ROOT` names), and for apps the SDK's build tools, a platform and a Java
  kit, all of which Android Studio installs. macOS and Linux build for Android.
- For packages built by cargo (`[native.cargo]`, as `wgpu` is), the Rust standard library
  of the target: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim
  aarch64-linux-android`.

`ebe doctor --target ios` (or `ios-sim`, `android`) looks for each of these and says what
is missing and how to get it, and names the simulator, the phones in reach and who would
sign an iPhone app.

## Programs and apps

A phone starts apps: on iOS a bundle whose program begins in UIKit, on Android a package
whose Java activity loads the program as a library. A project builds an app when one of its
packages says how an app starts, as `sdl3` does (`entry` in its `[native.ios]`, `activity`
and `java` in its `[native.android]`), so a program on SDL, on `wgpu_sdl3`, on `raven` or on
`ebegine` is an app, with the `fn main` and the loop it has on a desktop.

A program with no such package is a plain one: a command-line tool, or a project's tests.
`ebe run` and `ebe test` start it as it is, with its arguments and its output in the
terminal and its exit code as theirs:

- in the simulator through `xcrun simctl spawn`. The simulator that is running is used;
  when none is, the newest iPhone is started and waited for.
- on Android through `adb`, from a directory under `/data/local/tmp`. The device that is
  connected is used; when none is, the first virtual device is started and waited for.
- not on an iPhone, which starts apps only.

`ebe test --target ..` builds the tests for the phone and runs them there, with the
filters and the report of a desktop run, `--coverage` included. `--profile <name>` picks a
[profile](packages-and-native.md#profiles-profile) as it does for a desktop build.

`--device <name>` on `ebe run` names the device, by its name or identifier, whatever its
kind. The variables `EBE_IOS_SIMULATOR`, `EBE_IOS_DEVICE` and `EBE_ANDROID_DEVICE` (or
`ANDROID_SERIAL`) do the same for every command, and `EBE_ANDROID_AVD` names the virtual
device to start.

## Apps

`ebe bundle --target ..` makes the app, and `ebe run --target ..` makes it, installs it and
starts it with the arguments after `--`; what the program prints comes to the terminal, and
Ctrl-C ends it.

| | iOS | Android |
|---|---|---|
| What is made | `<Name>.app` under `.ebe/bundle/ios-sim/` or `.ebe/bundle/ios/` | `<Name>.apk` under `.ebe/bundle/android/` |
| From `[metadata]` | name, `id`, version, icon, `resources`, `orientations` | the same |
| Its own section | `[metadata.ios]`: `min_os`, `device_family`, `plist`, `team`, `profile`, `entitlements` | `[metadata.android]`: `min_sdk`, `target_sdk`, `version_code`, `permissions`, `meta_data`, `manifest`, `keystore`, `profileable` |
| Signed | for this machine in the simulator; for a device as a development build of Xcode's is | with the Android debug key |
| The program's own files | beside the program, in the bundle | in the package, under `assets/` |

[`ebe bundle`](packages-and-native.md#ebe-bundle) has each of these in full: the layers of
`Info.plist`, how a provisioning profile is chosen for an iPhone, the tools an Android
package is made with.

An iPhone takes an app when it is signed by a developer under a provisioning profile that
names the phone. `ebe` signs with the certificate and the profiles Xcode left on the Mac and
asks nothing of Apple. When no profile covers the app, the error says which condition none
met, and the way on is [the Xcode project](#projects-for-xcode-and-android-studio): Xcode
makes the profile on its first build for the phone, and `ebe run --target ios` finds it
from then on. The phone has to be paired with Xcode, unlocked and in Developer Mode.

## Projects for Xcode and Android Studio

For the App Store and Google Play, and for the debuggers and profilers of the two tools:

```sh
ebe bundle --target ios --export-project       # ios/<package>.xcodeproj
ebe bundle --target android --export-project   # android/, a Gradle project
```

The project holds what its tool makes itself (the `Info.plist` or manifest, the icon, the
signing settings, Android's Java sources) and a build step that runs `ebe` for the program
and its resources, so the app Xcode archives or Gradle bundles has the program `ebe build`
makes. It is written anew from `ebe.toml` by each export. See
[*Projects for Xcode and Android Studio*](packages-and-native.md#projects-for-xcode-and-android-studio).

SDKs that come as Apple xcframeworks or as Maven libraries (an ads SDK, a sign-in SDK) are
named by the package that wraps them: `xcframeworks` in `[native.ios]`, which `ebe` links
into the app itself, and `[native.android.gradle]`, whose libraries only the Gradle
project brings in, since Gradle resolves what they need in turn. Such a package's code
asks at run time whether the Java classes are there, so the package `ebe` makes alone
still runs, without the SDK.

## Code that differs on a phone

`#[cfg]` knows the two systems and two words for what systems share:

```ebe
#[cfg(os = "ios")]          // iPhone, iPad and the simulator
#[cfg(os = "android")]
#[cfg(apple)]               // macOS and iOS: Darwin, Mach, Foundation
#[cfg(linux_like)]          // Linux, Android and the browser: the Linux kernel's interfaces
```

Both are `family = "unix"`. `os = "macos"` and `os = "linux"` mean those systems alone, so a
declaration that holds for the kernel and not for the desktop wants `apple` or `linux_like`.
In `ebe.toml`, `[native.ios]`, `[native.android]` and `[native.apple]` (macOS and iOS)
narrow a package's C sources, flags and frameworks the same way (see
[*Native C*](packages-and-native.md#native-c--objective-c-builds-native)).

What `core` does differently:

- An iOS program cannot start other programs: `core::process` answers with an error.
  Android has no hard links.
- Directories. An app has a place of its own and nothing else: `core::env` and
  `core::app::project_dirs` give directories inside the app's container on iOS and its
  private storage on Android, and `core::app::resource_dir()` is where `resources` of
  `[metadata]` are.
- On Android the resources stay inside the package, where `core::fs` does not reach.
  `sdl3::load_file`, and `ebegine::files` over it, read them by the same relative paths;
  an engine's `Source::resources()` hides the difference.
- Standard output of an Android app goes to the system's log under the tag `ebe`, which
  `ebe run` shows.

A game on [`ebegine`](../vendor/ebegine/README.md#on-phones) is told when it leaves the
screen and comes back, where the notch and the system's bars are, and how big to draw, and
has an on-screen stick and buttons that hold keys.

## What builds for phones

`core`, and of the vendored packages: `sdl3` with `sdl3_image`, `sdl3_ttf` and
`sdl3_mixer`; `imgui` on `imgui_sdl3`; `wgpu` and `wgpu_sdl3` (Metal on iOS, Vulkan on
Android); `raven` (Metal on iOS, Vulkan on Android); `ebegine` and the packages it draws
on; `lua`, `zstd`, `box3d`, `meshopt`, `ufbx`, `basisu` and `texenc`; `tracy` as calls that
do nothing.

Not yet:

- `raylib`, GLFW and the packages on them (`engine3d`, `gamekit`, `imgui_raylib`,
  `imgui_glfw`), which draw with desktop OpenGL, and `libui`.
- `tls`, and so `https` and secure WebSockets: a phone has no OpenSSL to link against.
  `iroh` is not built for phones either.
- There is no OpenGL ES backend under `wgpu` here, so an Android device needs Vulkan.
- `ebe watch --target`, a debugger attached by `ebe`, 32-bit Android and the x86-64
  emulator and simulator.

## Testing the compiler itself

`just test-ios` and `just test-android` run `crates/ebe/tests/mobile.rs`: a plain program,
a project's tests, the engine's cube as an app, and the exported projects (built by
`xcodebuild`; by Gradle when `EBE_TEST_GRADLE` names one). Every `cargo test` also checks
`core` and the vendored packages for the three targets, which takes neither Xcode nor the
NDK.
