# Building for iPhone and Android

This guide shows how to build Ebe programs for iOS and Android, run them in a simulator or
on a device, and package them as apps. It is for programmers who already build Ebe
programs for the desktop.

## Targets

`--target` on `ebe build`, `check`, `run`, `test` and `bundle` selects the phone to build
for:

| `--target` | Builds for | Runs on |
|---|---|---|
| `ios-sim` | `aarch64-apple-ios-sim` | the iOS simulator on this Mac |
| `ios` | `aarch64-apple-ios` | an iPhone or iPad |
| `android` | `aarch64-linux-android` | an Android phone, or the emulator on a Mac with Apple silicon or another arm64 machine |

The oldest supported systems are iOS 16 and Android 9 (API level 28), both on arm64.

A phone build always uses the LLVM backend, whatever `--backend` is set to. It does not go
through the daemon. It keeps its files apart from the desktop build's, in
`.ebe/target/<triple>/<profile>/`.

```sh
ebe run --target ios-sim             # in the simulator
ebe run --target android             # on the phone that is plugged in, or the emulator
ebe run --target ios                 # on the iPhone that is paired with Xcode
ebe test --target ios-sim            # the project's tests, in the simulator
ebe bundle --target android          # .ebe/bundle/android/dev/<Name>.apk
```

## Requirements

- An `ebe` with the LLVM backend. A nightly has it built in. A compiler built from source
  needs `--features llvm` (see [Getting started](getting-started.md)).
- For iOS, a Mac with Xcode. Xcode provides the iOS SDK, the simulator, `codesign` and
  `devicectl`.
- For Android, the Android NDK. Ebe uses the newest NDK under `$ANDROID_HOME/ndk`, or the
  one that `ANDROID_NDK_ROOT` points to. Apps also need the Android SDK's build tools, an
  SDK platform and a Java Development Kit. Android Studio installs all of these. You can
  build for Android on macOS and on Linux.
- For packages that Cargo builds (`[native.cargo]`, such as `wgpu`), the Rust standard
  library for the target:
  `rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android`.

`ebe doctor --target ios` (or `ios-sim`, or `android`) checks for each of these. It
reports what is missing and how to install it. It also lists the simulator, the phones it
can reach and the developer identity that would sign an iPhone app.

## Command-line programs and apps

A phone starts apps, not bare executables:

- On iOS, an app is a bundle whose program starts in UIKit.
- On Android, an app is a package whose Java activity loads the program as a library.

A project builds an app when one of its packages declares how an app starts. The `sdl3`
package does this, with `entry` in its `[native.ios]` section, and `activity` and `java`
in its `[native.android]` section. So a program built on `sdl3`, `wgpu_sdl3`, `raven` or
`ebegine` is an app. It keeps the same `fn main` and main loop it has on the desktop.

### Running command-line programs

A project without such a package builds a plain program, such as a command-line tool or a
project's tests. `ebe run` and `ebe test` start it directly. Its arguments and its output
stay in the terminal, and its exit code becomes the exit code of `ebe run` or `ebe test`.

- In the iOS simulator, Ebe starts the program with `xcrun simctl spawn`. It uses the
  simulator that is running. When none is running, it starts the newest iPhone simulator
  and waits for it.
- On Android, Ebe starts the program with `adb`, from a directory under
  `/data/local/tmp`. It uses the device that is connected. When none is connected, it
  starts the first virtual device and waits for it.
- On an iPhone, a plain program cannot run, because an iPhone starts only apps.

`ebe test --target ...` builds the tests for the phone and runs them there. Filters and the
report work as in a desktop run, and so does `--coverage`. `--profile <name>` selects a
[profile](packages-and-native/dependencies.md#profiles-profile) as it does for a desktop build.

### Choosing the device

`--device <name>` on `ebe run` selects the device by its name or identifier. It works for
simulators, emulators and physical devices. These environment variables select the device
for every command:

| Variable | Selects |
|---|---|
| `EBE_IOS_SIMULATOR` | the iOS simulator |
| `EBE_IOS_DEVICE` | the iPhone or iPad |
| `EBE_ANDROID_DEVICE` (or `ANDROID_SERIAL`) | the Android device |
| `EBE_ANDROID_AVD` | the Android virtual device to start |

## Building and running apps

`ebe bundle --target ...` builds the app. `ebe run --target ...` builds the app, installs
it and starts it with the arguments after `--`. The program's output appears in the
terminal, and Ctrl-C ends the program.

| | iOS | Android |
|---|---|---|
| Output | `<Name>.app` under `.ebe/bundle/ios-sim/` or `.ebe/bundle/ios/` | `<Name>.apk` under `.ebe/bundle/android/` |
| Settings from `[metadata]` | name, `id`, version, icon, `resources`, `orientations` | the same |
| Platform section | `[metadata.ios]`: `min_os`, `device_family`, `plist`, `team`, `profile`, `entitlements` | `[metadata.android]`: `min_sdk`, `target_sdk`, `version_code`, `permissions`, `meta_data`, `manifest`, `keystore`, `profileable` |
| Signing | For the simulator, signed for this Mac only. For a device, signed the way Xcode signs a development build. | Signed with the Android debug key. |
| The program's resource files | beside the program, in the bundle | in the package, under `assets/` |

[`ebe bundle`](packages-and-native/shipping.md#ebe-bundle) describes each of these in full: the
layers of `Info.plist`, how Ebe chooses a provisioning profile for an iPhone, and the tools
that build an Android package.

### Signing for an iPhone

An iPhone installs an app only when a developer has signed it under a provisioning profile
that names the phone. `ebe` signs with the certificate and the profiles that Xcode left on
the Mac. It does not contact Apple.

When no profile covers the app, the error message reports which condition no profile met.
To fix it, use [the Xcode project](#projects-for-xcode-and-android-studio). Xcode creates
the profile on its first build for the phone, and `ebe run --target ios` finds that profile
from then on.

The phone must be paired with Xcode, unlocked and in Developer Mode.

## Projects for Xcode and Android Studio

To publish to the App Store or Google Play, or to use the debuggers and profilers of Xcode
and Android Studio, export a project:

```sh
ebe bundle --target ios --export-project       # ios/<package>.xcodeproj
ebe bundle --target android --export-project   # android/, a Gradle project
```

The exported project contains the files that Xcode or Gradle would otherwise create: the
`Info.plist` or manifest, the icon, the signing settings, and on Android the Java sources.
It also contains a build step that runs `ebe` to build the program and its resources. So
the app that Xcode archives, or that Gradle bundles, contains the same program that
`ebe build` makes. Each export writes the project again from `ebe.toml`. See
[*Projects for Xcode and Android Studio*](packages-and-native/shipping.md#projects-for-xcode-and-android-studio).

### Third-party SDKs

Some SDKs come as Apple xcframeworks or as Maven libraries, such as an ads SDK or a
sign-in SDK. The Ebe package that wraps such an SDK names it in its manifest:

- `xcframeworks` in `[native.ios]` names xcframeworks. `ebe` links them into the app
  itself.
- `[native.android.gradle]` names Maven libraries. Only the exported Gradle project
  includes them, because Gradle resolves their own dependencies.

The package's code checks at run time whether the SDK's Java classes are present. So the
Android package that `ebe` builds without Gradle still runs, without the SDK.

## Code that differs on a phone

`#[cfg]` accepts `os = "ios"` and `os = "android"`, and two names for groups of systems:

```ebe
#[cfg(os = "ios")]          // iPhone, iPad and the simulator
#[cfg(os = "android")]
#[cfg(apple)]               // macOS and iOS: Darwin, Mach, Foundation
#[cfg(linux_like)]          // Linux, Android and the browser: the Linux kernel's interfaces
```

iOS and Android are both `family = "unix"`. `os = "macos"` and `os = "linux"` match only
those desktop systems. For a declaration that depends on the kernel rather than the
desktop system, use `apple` or `linux_like`.

In `ebe.toml`, the sections `[native.ios]`, `[native.android]` and `[native.apple]` (macOS
and iOS) select a package's C sources, flags and frameworks in the same way (see
[*Native C*](packages-and-native/native.md#native-c-and-objective-c-builds-native)).

### Differences in the core library

- An iOS program cannot start other programs. `core::process` returns an error.
- Android has no hard links.
- An app can use only its own directories. On iOS, `core::env` and
  `core::app::project_dirs` return directories inside the app's container. On Android,
  they return directories in the app's private storage. `core::app::resource_dir()`
  returns the directory that holds the `resources` listed in `[metadata]`.
- On Android, the resources stay inside the package, where `core::fs` cannot read them.
  `sdl3::load_file`, and `ebegine::files`, which is built on it, read them by the same
  relative paths. An engine's `Source::resources()` hides the difference.
- The standard output of an Android app goes to the system log under the tag `ebe`.
  `ebe run` shows it.

A game on [`ebegine`](../vendor/ebegine/README.md#on-phones) is notified when it leaves the
screen and when it comes back. It is told where the notch and the system bars are, and how
large to draw. It also has an on-screen stick and buttons that act as keys.

## Packages that build for phones

These build for phones:

- `core`
- `sdl3`, with `sdl3_image`, `sdl3_ttf` and `sdl3_mixer`
- `imgui`, on `imgui_sdl3`
- `wgpu` and `wgpu_sdl3` (Metal on iOS, Vulkan on Android)
- `raven` (Metal on iOS, Vulkan on Android)
- `ebegine` and the packages it uses
- `lua`, `zstd`, `box3d`, `meshopt`, `ufbx`, `basisu` and `texenc`
- `tracy`, whose calls do nothing on a phone

These do not build for phones yet:

- `raylib`, GLFW and the packages built on them (`box3d_raylib`, `imgui_raylib`,
  `imgui_glfw`), which draw with desktop OpenGL. `libui` does not build either.
- `tls`, and with it HTTPS and secure WebSockets, because a phone has no OpenSSL to link
  against. `iroh` does not build for phones either.

Other limits:

- On an Android device without Vulkan, `ebegine` falls back to OpenGL ES, which has the
  Baseline tier. That path has not been tested on a device.
- `ebe watch --target` is not supported.
- `ebe` cannot attach a debugger to a program on a phone.
- 32-bit Android and the x86-64 emulator and simulator are not supported.

## Testing the compiler on phones

`just test-ios` and `just test-android` run `crates/ebe/tests/mobile.rs`. It tests a plain
program, a project's tests, the engine's cube as an app, and the exported projects.
`xcodebuild` builds the Xcode project. Gradle builds the Android project when
`EBE_TEST_GRADLE` names a Gradle executable. Every `cargo test` also checks `core` and the
vendored packages for the three targets, which needs neither Xcode nor the NDK.
