# Shipping a program

This page shows how to give a program a name, an icon and a version, and how to package it
the way each system installs programs. The results are a macOS application, a Linux tree
and AppImage, a Windows folder, a web page, an iOS app or an Android package. The page is
for a programmer who wants to hand a program to other people.
[Building for iPhone and Android](../mobile.md) covers the phone targets from the start.

## Application metadata (`[metadata]`)

`[metadata]` sets how a program is named and shown on the system it runs on. `ebe bundle`
and the build take the icon, the name and the version from it. A program reads the same
values about itself through `core::app`.

```toml
[metadata]
name = "Example Game"                # the name people see; the program's name when not given
id = "dev.example.game"       # bundle id, desktop entry, Wayland app id; letters, digits, `.`, `-`
version = "0.3.0"                  # the package's version when not given
description = "A tiny roguelike"
copyright = "(c) 2026 Someone"
organization = "Example"           # who makes it: the folder above the program's on Windows
icon = "assets/icon.png"           # one square PNG of 256 pixels or more; 1024 is best
categories = ["Game"]              # of the Linux desktop entry
resources = ["assets"]             # what `ebe bundle` copies beside the program
windows_subsystem = "gui"          # "console" (the default) or "gui": no console window on Windows
orientations = ["landscape"]       # how a phone app may be held; every way when not given

[metadata.emscripten]
icon = "assets/icon-web.png"       # in the browser only

[metadata.ios]
min_os = "16.0"                    # the oldest iOS the app runs on (16.0 when not given)
team = "ABCDE12345"                # the development team that signs it, when there are several
profile = "The Game Development"   # the provisioning profile: its name, its identifier or its file
device_family = ["iphone", "ipad"] # both when not given
entitlements = "ios/app.entitlements"
plist = "ios/extra.plist"          # entries added to the app's Info.plist

[metadata.android]
id = "dev.example.game"       # a Java package: parts of letters, digits and `_`, joined by `.`
min_sdk = 28                       # the oldest Android, as its API level (28, Android 9, when not given)
target_sdk = 36
version_code = 3                   # made of the version when not given: 1.2.3 is 10203
permissions = ["android.permission.INTERNET"]
meta_data = { "com.example.sdk.APP_ID" = "abc" }  # <meta-data> entries of the <application>
keystore = "android/keystore.properties"  # release signing of the exported Gradle project
profileable = true     # simpleperf may profile a release build (one that is measured)

[bin.editor.metadata]              # the program `editor` (see `[bin]`)
name = "Example Game Editor"
icon = "assets/editor.png"
```

Paths in `[metadata]` are relative to `ebe.toml`. Ebe checks every layer for every system.
An icon that is missing, is not a PNG, is not square or is smaller than 256 pixels is an
error in `ebe.toml`.

### Metadata layers

The settings that apply to a program come from these layers, from the least to the most
specific:

1. `[metadata]`
2. `[metadata.desktop]`, for macOS, Linux and Windows
3. `[metadata.<system>]`, where `<system>` is `macos`, `linux`, `windows`, `emscripten`,
   `ios` or `android`
4. The same three layers under `[bin.<name>.metadata]`, for the program `<name>`

A build for the browser or a phone takes its own section, and neither `desktop` nor the
host's section. `[native]` sections work the same way.

A field set in a more specific layer replaces the field below it. Lists are replaced too,
not joined.

### Phone settings

`orientations` accepts `portrait`, `portrait-upside-down`, `landscape` (either side),
`landscape-left` and `landscape-right`.

`min_os` and `min_sdk` in the project's own `[metadata]` layers also set the system version
that all code is compiled for. `IPHONEOS_DEPLOYMENT_TARGET` or `ANDROID_API` in the
environment take precedence over them. The oldest versions `ebe` builds for are iOS 13 and
Android API level 28.

Android identifies an app by a Java package name, which cannot contain `-`. An `id` with
`-` therefore needs a separate `id` in `[metadata.android]`. Without any `id`, an Android
app's id is `com.example.<name>`.

### Android settings

`meta_data` lists the `<meta-data android:name=".." android:value=".." />` entries of the
manifest's `<application>` element. Libraries read their settings from these entries. For
example, an ads SDK reads its app id from one. Both the package that `ebe` makes and the exported
Gradle project contain them.

`keystore` names a properties file that the exported Gradle project uses to sign its
release variant. The file holds Gradle's usual keys: `storeFile`, `storePassword`,
`keyAlias` and `keyPassword`. `storeFile` is relative to the properties file. While the
file is missing, the project signs with the debug key and reports that. Keep both the
properties file and the keystore out of version control.

`profileable = true` adds `<profileable android:shell="true" />` to the manifest. With it,
`simpleperf` and Android Studio's profilers can inspect a release build, which is otherwise
closed to them. A development build is debuggable and does not need this key. Use it for a
build that you measure, in a separate `[bin.<name>.metadata.android]`, not for the build
you ship.

### Icons

Ebe scales the one PNG down to the sizes each system needs, and never scales it up. The
results are kept in `.ebe/build/app/`.

In the browser, each program's page has the program's name as its title and its icon as
the favicon (`<program>-icon.png` beside the page, at 192 pixels). Both come from the
`emscripten` layers.

### Reading metadata at run time

These functions return the values of the running program's metadata:
`core::app::name()`, `id()`, `version()`, `organization()` and `icon_png()`. `icon_png()`
returns the icon at 256 pixels, to set on a window.

`core::app::project_dirs()` returns the program's directories for settings, caches and
data. Their names come from the metadata (see `core::env::ProjectDirs`):

| System | Directory name |
|---|---|
| macOS | `id` |
| Linux | `name` in lowercase, without spaces |
| Windows | `organization\name` |

`organization` names a folder, so it cannot contain `\ / : * ? " < > |`. On Windows it is
also the company name in the `.exe` file's version resource.

### Windows executables

On Windows, `ebe build` puts the icon (16 to 256 pixels) and a version resource into each
program's `.exe` file. The version resource holds the name, description, version,
copyright and file name. Ebe writes these resources itself and passes them to the linker,
so no resource compiler is needed. Explorer shows them.

The icon is stored as the group `GLFW_ICON`. The windows of `vendor/raylib`, `vendor/sdl3`,
GLFW and `vendor/libui` use that icon without extra code.

`windows_subsystem = "gui"` starts the program without a console window. Anything the
program prints is then lost.

A `CC` that names a GNU compiler leaves the resources out, with a note.

### The icon on windows

A window shows an icon only when the program sets one at run time. On macOS the Dock shows
the icon, since windows there have no icon. Each vendored library sets the icon from
`[metadata]` with one call:

```ebe
raylib::init_window(800, 450, "Gap Hopper");
raylib::use_app_icon();                     // or raylib::set_window_icon_png(png)

sdl3::use_app_metadata().unwrap();          // before sdl3::init: name, version, id
let window = Window::new("Sketch", 800, 600, 0).unwrap();
window.use_app_icon().unwrap();             // or window.set_icon_png(png)
```

These functions scale the icon down to 128 pixels for a window, because X11 receives a
window's icon in one request, which a larger icon does not fit in.

On Wayland a window has no icon. The desktop entry named after the program's `id`, which
`ebe bundle` writes, provides the icon, and `sdl3::use_app_metadata` sets `id` as the
window's app id. `vendor/raylib/examples/flappy` does all of this.

## Cooking assets (`[assets]`)

Cooking is making a program's files ready for loading before the program runs, such as
compressing textures into the GPU's block format. `[assets] cook` names an example of the
package that does it:

```toml
[assets]
cook = "cook"                      # examples/cook.ebe

[dev-dependencies]
ebegine_bake = { vendor = true }   # linked into examples, not into the program
```

`ebe run` and `ebe bundle` run that example first, in the project's directory, with one
argument for the system they build for: `desktop`, `ios`, `android` or `web`. The example
runs on the machine that builds, also for a phone. When it fails, the command fails.
`ebe run --example` does not cook.

The example is an ordinary program, so it decides what to make and where. It should skip
the files that have not changed, as `ebegine_bake` does, because it runs before every
`ebe run`. `examples/loading` is a complete case. [Loading assets](../ebegine.md#loading-assets)
describes the files ebegine reads.

## `ebe bundle`

`ebe bundle` builds the programs and lays each one out the way its system installs
programs. It accepts `--release`, `--bin` and `--target` as `ebe build` does. The result
goes under `.ebe/bundle/<system>/<profile>/`.

| System | What `ebe bundle` makes |
|---|---|
| macOS | `The Game.app` for each program, with `Contents/MacOS/<program>`, an `Info.plist` (name, id, version, copyright), the icon as `Resources/<program>.icns` and the resources in `Resources/`. When `codesign` is available, the app is signed for this machine with `codesign -s -`. |
| Linux | One tree for the project, to copy into `~/.local` or `/usr`: `bin/<program>`, `share/applications/<id>.desktop`, the icon at 16 to 512 pixels in `share/icons/hicolor/`, and the resources in `share/<program>/`. The desktop entry has `Terminal=true` unless `windows_subsystem = "gui"`. Also `The Game.AppDir` for each program (see below). |
| Windows | One directory with each `.exe` file, which already carries its icon, and the resources beside it. The same directory is also packed as `<package>.zip`. |
| Browser | One directory for each program, with the page as `index.html`, its `.js`, `.wasm` and `.data` files, and the icon. |
| iOS (`--target ios-sim`, `--target ios`) | `The Game.app` for each program, under `.ebe/bundle/ios-sim/` or `.ebe/bundle/ios/`. See [iOS apps](#ios-apps). |
| Android (`--target android`) | `The Game.apk` for each program. See [Android packages](#android-packages). |

### Linux AppImages

The `The Game.AppDir` directory holds the same files as the Linux tree, under `usr/`, with
the desktop entry, the icon and `AppRun` at the top. When `appimagetool` is installed, or
`APPIMAGETOOL` names it, `ebe bundle` packs the directory into
`The_Game-<version>-<arch>.AppImage`. An AppImage needs an icon.

A Linux program runs only on systems whose C library is at least as new as the newest one
it was linked against. `ebe bundle` reports that version, for example
`needs glibc 2.34 or newer`. For an AppImage that runs on most systems, including a Steam
Deck, bundle on an older system or inside the Steam Runtime. The Steam Runtime `sniper` has
glibc 2.31.

### Finding resources (`resource_dir`)

`core::app::resource_dir()` returns the directory of the program's resources, wherever the
program runs:

| Where the program runs | `resource_dir()` |
|---|---|
| A macOS application | `Contents/Resources` |
| The Linux tree or an AppDir | `share/<program>` |
| An iOS app, a Windows directory and other layouts | the directory of the executable |
| Under `ebe run` | the project's directory |

So `resource_dir().join("assets/font.ttf")` works before and after bundling.

### iOS apps

An iOS app is flat, as iOS bundles are. It holds the program, the `Info.plist`, the icon
and the resources beside the program. The icon is a compiled asset catalog (`Assets.car`),
which Xcode's `actool` makes from the one PNG, scaled to 1024 pixels.

For the simulator the app is signed for this machine, which is all a simulator requires.
For a device the app is signed as a development build (see
[Signing for an iPhone](#signing-for-an-iphone)).

Only a program that is an app is bundled for iOS. A program is an app when it uses a
package with an `entry` in `[native.ios]`, as `sdl3` has.

`ebe bundle` builds an app's `Info.plist` in these layers, each laid over the one before:

1. The name, id, version, `min_os`, `device_family` and `orientations` from `[metadata]`.
   Without `orientations`, the app allows every orientation, except upside down on a phone.
2. The `plist` of each package's `[native.ios]`. SDL's names its scene delegate.
3. The icon.
4. The `plist` of `[metadata.ios]`, which wins over everything before it.

A dictionary is merged into the one below, entry by entry. Any other value replaces the one
below. A `plist` file may be XML, binary or JSON.

### Running in the iOS simulator

`ebe run --target ios-sim` makes the app, installs it in the simulator and starts it. It
uses the simulator that is running, or starts the newest iPhone simulator. The program's
output appears in the terminal, its arguments are those after `--`, and Ctrl-C ends it.
The simulator does not report how an app ended, so `ebe run` always exits with status 0.

### Signing for an iPhone

An iPhone starts an app only when a developer has signed it under a provisioning profile
from Apple. The profile names the developer's certificate, the app and the phone.

`ebe bundle --target ios` signs with the profiles and certificates that Xcode left on the
Mac. It reads the profiles that Xcode keeps in
`~/Library/Developer/Xcode/UserData/Provisioning Profiles`, and in
`~/Library/MobileDevice/Provisioning Profiles` for older Xcode versions. It takes a profile
that covers the app's `id`, is still valid and names a certificate whose key is in the
keychain. When several profiles qualify, it prefers:

1. a development profile over a distribution profile,
2. a profile for this app over one for a family of apps such as `TEAM.*`,
3. the profile that stays valid longest.

`ebe bundle` embeds the profile in the app as `embedded.mobileprovision` and signs the app
with `codesign` and that certificate. The app is signed as `TEAM.<id>`, with the team's
identifier, and with `get-task-allow` under a development profile.

- `entitlements` in `[metadata.ios]` names a property list with more entitlements, which
  the profile must allow.
- `team` chooses among the profiles of several teams.
- `profile` names one profile, by its name, its identifier or its file.

`ebe` creates nothing at Apple. When no profile fits, it reports which condition no profile
met, and leaves the app signed for this machine. To get a profile, export an Xcode project
with `--export-project` (see
[Projects for Xcode and Android Studio](#projects-for-xcode-and-android-studio)) and build
it once in Xcode, which creates a profile for the app. `ebe` finds that profile afterwards.

`ebe doctor --target ios` reports who would sign and which iPhones are in reach.

### Running on an iPhone

`ebe run --target ios` signs the app for the phone it runs on. It skips profiles that do
not list that phone, and the build fails when no profile is left. Then it installs and
starts the app through Xcode's `devicectl`. The program's output appears in the terminal
until the program ends, and Ctrl-C ends it.

The phone must be paired with Xcode and in reach, by cable or on the Mac's network. It must
be unlocked, with Developer Mode on. `--device <name>` chooses among several phones by the
phone's name or identifier, and `EBE_IOS_DEVICE` does the same. `--device` also names the
simulator for `--target ios-sim` and the Android device for `--target android`.

### Android packages

An Android package (`.apk`) holds:

- the manifest, with the id, version, `min_sdk`, `target_sdk`, `version_code`,
  `permissions` and `orientations`,
- the icon at the five launcher sizes,
- the Java code of the packages (`java` in `[native.android]`), compiled to `classes.dex`,
- the program as `lib/arm64-v8a/libmain.so`,
- the resources under `assets/`.

The program is linked with `-Bsymbolic-functions`, so its calls to its own functions go
straight to them instead of through the linkage table.

The package is aligned and signed with the debug key of the Android tools,
`~/.android/debug.keystore`. Ebe creates the key when it is missing. An emulator and a
phone in developer mode accept this key.

Ebe makes the package with the Android SDK's own tools and without Gradle:

- `aapt2` compiles the manifest and the icon.
- `javac` and `d8` compile the Java sources. Ebe keeps the results until the sources
  change.
- `zipalign` and `apksigner` finish the package.

The tools come with Android Studio. `ebe doctor --target android` reports what it found.
`ANDROID_HOME` and `JAVA_HOME` point Ebe at other installations.

A program is an app when a package it uses names an `activity` in `[native.android]`, as
`sdl3` does. The program is then linked as a library, which the activity loads.

`manifest` in `[metadata.android]` names a manifest file of the project to use instead of
the one Ebe writes.

`ebe run --target android` installs the package on the connected device or the emulator,
and starts an emulator when none is running. It starts the activity with the arguments
after `--`. It shows what the program prints, which is the log lines tagged `ebe`, until
the program's process ends. Ctrl-C stops the app.

### Projects for Xcode and Android Studio

`ebe` signs only for the developer's own phones. App stores require steps that their own
tools perform, so `ebe bundle --export-project` writes a project for those tools:

```sh
ebe bundle --target ios --export-project       # ios/<package>.xcodeproj
ebe bundle --target android --export-project   # android/, a Gradle project
```

A directory after `--export-project` writes the project there instead.

The exported project compiles none of the program. It holds what its tool makes itself,
and a build step that runs `ebe` for the rest:

| | Xcode | Gradle |
|---|---|---|
| From `[metadata]` | a target for each program, with its `Info.plist` (the same layers as above), the icon as an asset catalog, and settings: identifier, version, `min_os`, `device_family`, `team`, `entitlements` | a module for each program, with its manifest, launcher icons and `build.gradle`: `applicationId`, version, `min_sdk`, `target_sdk`. The Java sources of the packages are compiled from where they are. |
| The build step | a script phase, before signing | a task before `preDebugBuild` and `preReleaseBuild` |
| What the step runs | `ebe bundle --target ios` (or `ios-sim`, for a simulator), with `--release` for the Release configuration | `ebe bundle --target android`, with `--release` for the release variant |

The build step asks `ebe` for the program and its resources only
(`--project-parts <dir>`), so the program in an app built by Xcode or Gradle is the one
that `ebe build` makes. The step runs the `ebe` that wrote the project, or the one that the
`EBE` environment variable names, or `ebe` on the `PATH`.

The step builds with the features given to the export. For example,
`ebe bundle --target ios --export-project --no-default-features --features store` writes a
project that always builds the program with only the `store` feature.

#### Building in Xcode

Xcode signs automatically. With `team` in `[metadata.ios]`, Xcode creates the provisioning
profile for the app on the first build for a device, and `ebe run --target ios` finds that
profile afterwards. Without `team`, choose the team under Signing & Capabilities. <!-- prose-allow: ampersand -->
Product > Archive makes the build for the App Store.

The build step copies a package's xcframeworks into the app, as `ebe bundle` does.

#### Building with Gradle

The Gradle project requires one version of Gradle and of the Android Gradle plugin. Android
Studio downloads them when it opens the directory. `gradle wrapper` adds `gradlew` for the
command line.

- `assembleDebug` makes a package signed with the debug key.
- `bundleRelease` makes the app bundle that Google Play accepts. It is signed as
  `signingConfigs` in the module's `build.gradle` specifies: with the key that `keystore`
  in `[metadata.android]` names, or with the debug key while there is none.

Libraries from Maven (`[native.android.gradle]` of a package) are only in the Gradle
project.

#### Exporting again

Each export writes the project again, from `ebe.toml` alone. Settings that should last
belong in `[metadata]`. A change made in Xcode or in a `build.gradle` file is lost at the
next export.

`local.properties` records where the Android SDK is on the machine that exported the
project. Do not share it.

## Building for the browser

`ebe build --target wasm32-emscripten` compiles the program to WebAssembly with the LLVM
backend and links it with [Emscripten](https://emscripten.org). The result is
`.ebe/web/<profile>/<name>.html`, with its `.js` and `.wasm` files, and a `.data` file when
files are preloaded.

`ebe run --target wasm32-emscripten` also serves the page on `http://127.0.0.1:8080`.
`-- --port N` changes the port, and `-- --no-open` keeps the browser from opening.

The build needs the Emscripten SDK, found in one of these ways:

- `emcc` on the `PATH`, for example after `source emsdk_env.sh`,
- `EMSDK` pointing at the SDK,
- `EMCC` and `EMAR` naming the tools.

The C sources of the packages are compiled with `emcc`, and their `[native.emscripten]`
sections apply. `link_args` there are passed to `emcc` from the project's directory:

```toml
[native.emscripten]
link_args = ["--preload-file", "assets"]   # files the program opens, under `assets/`
```

Because paths in `link_args` are relative to the project, a package that other projects
depend on cannot name its own files there. Its JavaScript goes in two other fields, whose
paths are relative to the package:

```toml
[native.emscripten]
js_libraries = ["web/lib.js"]   # emcc --js-library: the JavaScript side of functions the package calls
pre_js = ["web/pre.js"]         # emcc --pre-js: runs before the program's own JavaScript
```

A change to either file links the program again.

`EBE_EMCC_FLAGS` adds flags to every browser link.

A browser build runs in its own daemon (see
[Daemons per workspace configuration](../daemon-and-architecture.md#daemons-per-workspace-configuration))
and puts its programs in `.ebe/web/`. It keeps a separate stage cache and separate native
archives, so switching between the browser and the host does not compile everything again.

Processes, sockets, signals, terminals and `io::Poller` are not available in the browser.
Threads are available in a build that asks for them
([threads in the browser](#threads-in-the-browser)). These packages are available: `vendor/raylib`, `vendor/sdl3` and the packages built
on them (both draw with WebGL), `vendor/raven` (WebGL 2) and `vendor/wgpu` (WebGPU).

### Threads in the browser

A browser build has one thread unless the program's `ebe.toml` asks for more:

```toml
[native.emscripten]
threads = true
```

Emscripten then runs each thread in a _web worker_, and the workers share the program's
memory. Jobs, parallel loops and `thread::spawn` work as on other systems, and
`#[cfg(threads)]` holds. The build goes to `.ebe/web-threads/`.

The page must be _cross-origin isolated_, or the browser gives it no shared memory. The
server of the page has to send these headers, as `ebe run` does:

```text
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

- The workers start before `main`, one for each processor. A thread beyond that number
  starts only once the program has let the browser run, so joining it at once never returns.
- The browser's main thread must not wait long: it spins while it waits, and the page does
  not react.
- WebGPU objects belong to the thread that made the device. Create textures, buffers and
  pipelines on the main thread, and use jobs for reading and decoding.
- A package with `[native.cargo]` cannot be built this way, because Rust's standard library
  for the browser has no shared memory.
