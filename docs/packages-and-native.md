# Packages, Dependencies & Native C

Organise multi-package projects, import local or vendored dependencies, compile C/Objective-C libraries directly from `ebe.toml`, and pass structs across the C ABI by value.

## Package layout

An Ebe project is any directory containing an `ebe.toml` manifest and a `src/` tree:

```text
app/
├── ebe.toml
└── src/
    ├── main.ebe          # root package (contains fn main)
    └── geometry/
        ├── point.ebe     # package `geometry`
        └── shapes.ebe    # shares one namespace with point.ebe
```

- The manifest package name must be a single file name. Ebe uses it for the executable.
- Every directory under `src/` is a **package**. All `.ebe` files in the same directory see each other's items without imports.
- Items and struct fields are private to their package unless marked `pub`.
- Other packages are imported per file: `use geometry;`, `use geometry::Point;`, `use geometry::{Point, origin};`, or `use geometry::Point as P;`.
- Import cycles between packages are rejected at compile time. The root package cannot be imported.

## Several programs (`[bin]`)

A project builds the program whose `fn main` is in its root package, named after the
package. It can build more: each `[bin.<name>]` table names a package under `src/` whose
`main` is another program, built as `<name>`:

```toml
[package]
name = "game"

[bin.editor]
package = "tools/editor"     # src/tools/editor/, which has a `fn main`
```

- `ebe build` builds every program (`.ebe/build/game` and `.ebe/build/editor`);
  `ebe build --bin editor` only that one. `ebe run` runs the root package's program, or the
  only one there is; `ebe run --bin editor` the one named.
- A `[bin.<name>]` without `package` is the root package's program: it renames it. The root
  package is a program only when it has a `main`, or when no other program is declared.
- A program's package cannot be imported by another package: what programs share goes in
  a package of its own, which every program can use. `ebe test` runs the tests of every
  package, the programs' included.

## Examples (`[example]`)

A package's example programs live in `examples/` beside `src/`, found without being
declared, like Cargo's. `ebe check`, `ebe fmt` and the editor take them with the package; `ebe build`
and `ebe run` of the package's own program leave them out, so a broken example does not stop
it.

- `ebe run --example hello` builds and runs one; `ebe build --example hello` and `ebe build
  --examples` build them into `.ebe/build/examples/`. `--example` works with `watch` and
  `bundle` and with every `--target` too.
- An example of a directory runs with that directory as its working directory, so it opens
  `assets/font.ttf` as written; one of a single file runs where `ebe` was started.
- `ebe test` builds every example after the tests, and runs those whose main file ends in an
  `// Output:` comment, as a doc example's does, checking what they print (standard output)
  against it.
- In VS Code, **Run example** is shown above an example's `fn main`.
- `ebe doc` lists a package's examples on its page, each with the first paragraph of the
  `//!` comment its main file starts with and the command that runs it, and gives each a
  page of its own (`examples/<name>.html`): the whole comment, every file with the names it
  imports linked to their pages, and what it prints. Search finds them by name, and
  `ebe doc show examples::hello` (or `imgui::examples::hello` for a dependency's) prints
  one. A doc comment that shows a region of an example file links to the example's page.

```text
imgui/
  ebe.toml
  src/
  examples/
    hello.ebe              # the example `hello`: one file with a `fn main`
    explorer/              # the example `explorer`: a directory, its own top package
      main.ebe
      panels/panels.ebe    # a package of the example, `use panels;`
      assets/font.ttf
```

An example sees only the package's `pub` items, as a program that depends on it would, and
may use the package's dev-dependencies:

- It names the package by its name, `use imgui;` or `use imgui::table::Table;`, never by its
  packages' own names (`use table;` is an error there).
- Its own packages are found from its directory: `use panels;` in `explorer/main.ebe` is
  `explorer/panels/`.
- Nothing imports an example: not the package's code, and not another example.

`[example.<name>]` holds what one needs beyond that, shaped like `[bin.<name>]`:

```toml
[example.mcp-counter-bridge]
package = "mcp-counter/bridge"     # starts at vendor/mcp/examples/counter/bridge/, not the top package

[example.mcp-counter-bridge.metadata]
name = "Counter bridge"            # over [metadata], as [bin.<name>.metadata] is

[example.web-demo.native.emscripten]
link_args = ["-sASYNCIFY"]         # what [native.<target>] takes, for this example only
```

- `package` names a package inside `examples/`, its first part the example's directory; the
  example's top package when not given.
- `metadata` is a `[metadata]` layer, with sections for each target, on top of the
  package's (see [Application metadata](#application-metadata-metadata)). An example is an
  app of its own, so it does not take the package's `id`: unless its own layer sets one, its
  id is the package's with the example's name after it (`dev.example.engine.cube`, or
  `ebegine.cube` without an `id`, `com.example.ebegine.cube` on Android). `ebe bundle
  --example cube` puts the program at the top of its app under the example's name, and an
  exported Xcode or Gradle project has a target or module of that name.
- `native` is a `[native]` table with the same target sections, added to the package's
  own in a build of this example: its `libs`, `frameworks`, `link_args`, `js_libraries` and
  `pre_js` (an example builds no C sources of its own).
- An example and its tests link the package's dev-dependencies' `[native]` libraries; the
  package's own program does not.
- Paths in these tables are from the package's directory, as everywhere in `ebe.toml`: an
  example's icon is `icon = "vendor/raylib/examples/flappy/assets/icon.png"`, and its files go into a page
  with `link_args = ["--preload-file", "vendor/raylib/examples/flappy/assets@assets"]`, where it opens them
  as `assets/...`. `resources = ["vendor/raylib/examples/flappy/assets"]` puts the directory into a bundle
  or a phone's app as `assets`, under its own name.
- An unknown key is an error, and the name of an example is a single file name.

## Shared libraries (`[lib]`)

A project can be a library that programs in other languages load, made of its root package's
`#[export]` functions (see [*Calling C*](language/calling-c.md#exporting-a-function-by-name)):

```toml
[package]
name = "shapes"

[lib]
kind = "dynamic"     # a shared library
name = "shapes"      # the package's name when not given
```

- `ebe build` makes `.ebe/build/libshapes.dylib` on macOS (install name
  `@rpath/libshapes.dylib`), `libshapes.so` on Linux (soname `libshapes.so`) and
  `shapes.dll` on Windows, with the native archives of the project in it. A root package
  with a `main` is built as a program as well.
- The library has a copy of the core library of its own: a program that loads it shares no
  statics with it (its standard output is buffered apart, say), and values whose layout
  only Ebe knows (a `String`, a `Vec`) should not cross between them; pass numbers and
  pointers to plain C data.
- `core::dylib::Library` loads a library from an Ebe program; C links with
  `-L.ebe/build -lshapes`.

## Application metadata (`[metadata]`)

`[metadata]` says what a program is called and looks like to the system it runs on. It is
where `ebe bundle` and the build take the icon, the name and the version from, and what a
program reads about itself through `core::app`:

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

- **Layers.** What applies to a program is, from the least to the most specific:
  `[metadata]`, `[metadata.desktop]` (macOS, Linux and Windows),
  `[metadata.<macos|linux|windows|emscripten|ios|android>]`, then the same under
  `[bin.<name>.metadata]`. Like `[native]`, a build for the browser or a phone takes its own
  section and neither `desktop` nor the host's. A field set in a more specific layer
  replaces the one below, lists included: they are not joined.
- **Phones.** `orientations` takes `portrait`, `portrait-upside-down`, `landscape` (both
  sides), `landscape-left` and `landscape-right`. `min_os` and `min_sdk` of the project's
  own `[metadata]` layers are also what everything is compiled for (`IPHONEOS_DEPLOYMENT_TARGET`
  or `ANDROID_API` in the environment comes before them); iOS 13 and API 28 are the oldest
  `ebe` builds for. An Android app is known by a Java package, so an `id` with `-` needs
  one of its own in `[metadata.android]`; without any `id` the app is `com.example.<name>`.
- **Android's `meta_data`** are the `<meta-data android:name=".." android:value=".." />`
  entries of the manifest's `<application>`, which libraries read their settings from (an
  ads SDK its app id, for one); both the package `ebe` makes and the exported Gradle project
  have them. **`keystore`** names a properties file (`storeFile`, `storePassword`,
  `keyAlias`, `keyPassword`, Gradle's usual names; `storeFile` relative to the file) that
  the exported Gradle project signs its release variant with; while the file is missing it
  falls back to the debug key and says so. Keep both files out of version control.
  **`profileable = true`** adds `<profileable android:shell="true" />`, so that `simpleperf`
  (and Android Studio's profilers) can look into a release build, which is otherwise closed
  to them; a development build is debuggable and needs no such key. It is for a build that
  is measured, under a `[bin.<name>.metadata.android]` of its own, not for the shipped one.
- **Paths** are relative to `ebe.toml`. Every layer is checked, for every system: an icon
  that is missing, not a PNG, not square or smaller than 256 pixels is an error in
  `ebe.toml`.
- **The icon** is made into the sizes each system wants from the one PNG (scaled down, never
  up), kept in `.ebe/build/app/`.
- **In the browser** the page of each program is titled with its name and has its icon
  as a favicon (`<program>-icon.png` beside it, 192 pixels), from the `emscripten` layers.
- **At run time** `core::app::name()`, `id()`, `version()`, `organization()` and
  `icon_png()` (the icon at 256 pixels, for a window) tell each program what its own
  metadata says. `core::app::project_dirs()` gives the program's own directories for
  settings, caches and data, named from them: `id` on macOS, `name` in lower case without
  spaces on Linux, `organization\name` on Windows (see `core::env::ProjectDirs`).
- **The organization** names a folder, so it cannot have `\ / : * ? " < > |`; on Windows it
  is also the company in the `.exe`'s version resource.
- **On Windows** `ebe build` puts the icon (16 to 256 pixels) and a version resource (name,
  description, version, copyright, the file name) into each program's `.exe`, written by
  Ebe and handed to the linker, so no resource compiler is needed. Explorer shows them; the
  icon is the group `GLFW_ICON`, which the windows of `vendor/raylib`, `vendor/sdl3`,
  GLFW and `vendor/libui` pick up by themselves. `windows_subsystem = "gui"` starts the
  program without a console window (what it prints goes nowhere). A `CC` that names a GNU
  compiler leaves the resources out, with a note.

### The icon on windows

A window shows an icon only when the program gives it one at run time (on macOS the Dock
shows it, since windows have none of their own). The vendored libraries do it from
`[metadata]` with one call each:

```ebe
raylib::init_window(800, 450, "Gap Hopper");
raylib::use_app_icon();                     // or raylib::set_window_icon_png(png)

sdl3::use_app_metadata().unwrap();          // before sdl3::init: name, version, id
let window = Window::new("Sketch", 800, 600, 0).unwrap();
window.use_app_icon().unwrap();             // or window.set_icon_png(png)
```

They scale the icon down to 128 pixels for a window (X11 takes a window's icon in one
request, which a larger one does not fit in). On Wayland a window has no icon of its own:
the desktop entry named after the program's `id`, as `ebe bundle` writes, gives it one, and
`sdl3::use_app_metadata` makes `id` the window's app id. `vendor/raylib/examples/flappy` does all of this.

### `ebe bundle`

`ebe bundle` builds the programs (`--release`, `--bin` and `--target` as for `ebe build`) and
lays each out the way its system installs programs, under `.ebe/bundle/<system>/<profile>/`:

| System | What it makes |
|---|---|
| macOS | `The Game.app` for each program: `Contents/MacOS/<program>`, `Info.plist` (name, id, version, copyright), the icon as `Resources/<program>.icns`, the resources in `Resources/`. Signed for this machine with `codesign -s -` when it is there. |
| Linux | One tree for the project, to copy into `~/.local` or `/usr`: `bin/<program>`, `share/applications/<id>.desktop` (with `Terminal=true` unless `windows_subsystem = "gui"`), the icon at 16 to 512 pixels in `share/icons/hicolor/`, the resources in `share/<program>/`. And `The Game.AppDir` for each program, the same under `usr/` with the desktop entry, the icon and `AppRun` at the top, packed into `The_Game-<version>-<arch>.AppImage` when `appimagetool` is installed (or named in `APPIMAGETOOL`). |
| Windows | One directory with each `.exe`, which carries its icon already, and the resources beside it; and that directory as `<package>.zip`. |
| Browser | One directory for each program: the page as `index.html`, its `.js`, `.wasm` and `.data`, and the icon. |
| iOS (`--target ios-sim`, `--target ios`) | `The Game.app` for each program, flat as iOS bundles are: the program, `Info.plist`, the icon as a compiled asset catalog (`Assets.car`, made by Xcode's `actool` from the one PNG, scaled to 1024 pixels), the resources beside the program. For the simulator it is signed for this machine, which is all a simulator asks for; for a device as a development build is (below). Under `.ebe/bundle/ios-sim/` or `.ebe/bundle/ios/`. |
| Android (`--target android`) | `The Game.apk` for each program: the manifest (id, version, `min_sdk`, `target_sdk`, `version_code`, `permissions`, `orientations`), the icon at the five launcher sizes, the Java code of the packages (`java` in `[native.android]`) as `classes.dex`, the program as `lib/arm64-v8a/libmain.so` (linked with `-Bsymbolic-functions`: its calls to its own functions go straight to them, not through the linkage table), the resources under `assets/`. Aligned and signed with the debug key of the Android tools (`~/.android/debug.keystore`, made when it is not there), which is what an emulator and a phone in developer mode take. |

An iOS app's `Info.plist` is made in layers: the name, id, version, `min_os`,
`device_family` and `orientations` of `[metadata]` (every orientation when none is given,
without upside down on a phone), then the `plist` of each package's `[native.ios]` (SDL's
names its scene delegate), then the icon, then `plist` of `[metadata.ios]`, which has the
last word: a dictionary is laid over the one below entry by entry, anything else replaces
it. That file may be XML, binary or JSON. Only a program that is an app is bundled for iOS:
one that uses a package with an `entry` in `[native.ios]`, as `sdl3` has.

`ebe run --target ios-sim` on such a program makes the app, installs it in the simulator
(the one that is up, or the newest iPhone, started for it) and starts it; what the program
prints comes to the terminal, its arguments are those after `--`, and Ctrl-C ends it. The
simulator does not say how an app ended, so `ebe run` answers 0 whenever it did.

An iPhone starts an app only when it is signed by a developer, under a provisioning
profile from Apple that names the developer's certificate, the app and the phone. `ebe
bundle --target ios` signs with what Xcode left on the Mac: it reads the profiles Xcode
keeps (`~/Library/Developer/Xcode/UserData/Provisioning Profiles`, and
`~/Library/MobileDevice/Provisioning Profiles` of older versions), takes the one that
covers the app's `id`, is still valid and names a certificate whose key is in the
keychain (a development profile before a distribution one, a profile of this very app
before one for a family of them such as `TEAM.*`, then the one that lasts longest), puts
it in the app as `embedded.mobileprovision` and has `codesign` sign with that certificate.
The app is signed as `TEAM.<id>` with the team's identifier and, under a development
profile, `get-task-allow`; `entitlements` of `[metadata.ios]` names a property list with
more, which the profile has to allow. `team` chooses among the profiles of several teams,
and `profile` names one, by its name, its identifier or its file. `ebe` makes nothing at
Apple: when no profile fits it says which condition none met and leaves the app signed for
this machine, and the way on is the Xcode project of `--export-project` (below), where
Xcode makes a profile for the app; after one build there `ebe` finds it. `ebe doctor
--target ios` says who would sign and which iPhones are in reach.

`ebe run --target ios` signs the app for the phone it is going to (a profile that does not
list that phone is passed over, and the build fails when none is left), installs it and
starts it through Xcode's `devicectl`, with the program's output in the terminal until it
ends; Ctrl-C ends it. The phone is the one that is paired with Xcode and in reach, by
cable or on the Mac's network; it has to be unlocked, with Developer Mode on. `--device
<name>` chooses among several, by the phone's name or identifier (`EBE_IOS_DEVICE` does
the same). `--device` also names the simulator for `--target ios-sim` and the Android
device for `--target android`.

An Android package is made with the SDK's own tools and no Gradle: `aapt2` compiles the
manifest and the icon, `javac` and `d8` the Java sources (kept until they change),
`zipalign` and `apksigner` finish it. They come with Android Studio; `ebe doctor --target
android` says what was found (`ANDROID_HOME` and `JAVA_HOME` name others). A program is an
app when a package it uses names an `activity` in `[native.android]`, as `sdl3` does: it is
then linked as a library, which the activity loads. `manifest` in `[metadata.android]`
names a manifest of the project's own to use in place of the one written. `ebe run
--target android` installs the package on the connected device or the emulator (started
when none is up), starts the activity with the arguments after `--`, and shows what the
program prints (the log's lines tagged `ebe`) until its process is gone; Ctrl-C stops the
app.

#### Projects for Xcode and Android Studio

`ebe` signs for the developer's own phones and no further. What the stores ask for is done
by the tools the stores are built around, and `ebe bundle --export-project` writes a
project for them:

```sh
ebe bundle --target ios --export-project       # ios/<package>.xcodeproj
ebe bundle --target android --export-project   # android/, a Gradle project
```

A directory after `--export-project` puts the project there instead. Such a project
compiles nothing of the program. It holds what its tool makes itself, and a build step
that runs `ebe` for the rest:

| | Xcode | Gradle |
|---|---|---|
| From `[metadata]` | a target for each program with its `Info.plist` (the same layers as above), the icon as an asset catalog, and settings: identifier, version, `min_os`, `device_family`, `team`, `entitlements` | a module for each program with its manifest, launcher icons and `build.gradle`: `applicationId`, version, `min_sdk`, `target_sdk`; the Java sources of the packages are compiled from where they are |
| The build step | a script phase, before signing | a task before `preDebugBuild` and `preReleaseBuild` |
| What it runs | `ebe bundle --target ios` (or `ios-sim`, for a simulator), with `--release` for the Release configuration | `ebe bundle --target android`, with `--release` for the release variant |

The step asks `ebe` for the program and its resources only (`--project-parts <dir>`), so
the program in an app from Xcode or Gradle is the one `ebe build` makes. It runs the `ebe`
that wrote the project, or the one `EBE` names, or `ebe` on the `PATH`, with the features
the export was asked for: `ebe bundle --target ios --export-project --no-default-features
--features store` writes a project that builds the program that way every time.

Xcode signs automatically: with `team` in `[metadata.ios]` it makes the provisioning
profile for the app on the first build for a device (and `ebe run --target ios` finds that
profile afterwards); without it, choose the team under Signing & Capabilities. Product,
Archive makes what goes to the App Store. The Gradle project asks for one version of
Gradle and of the Android plugin, which Android Studio fetches when it opens the directory
(`gradle wrapper` adds `gradlew` for the command line); `assembleDebug` makes a package
signed with the debug key, `bundleRelease` the app bundle Google Play takes, signed as
`signingConfigs` in the module's `build.gradle` says: the release variant takes the
key `keystore` in `[metadata.android]` names, or the debug key while there is none.
Libraries from Maven (`[native.android.gradle]` of a package) are only in the Gradle
project, and Xcode's build step carries a package's xcframeworks into the app as `ebe
bundle` does.

The project is written anew by each export, from `ebe.toml` alone: what should last
belongs in `[metadata]`, and a change made in Xcode or in a `build.gradle` is gone with the
next export. `local.properties` says where the Android SDK is on the machine that exported
and is not a file to share.

A Linux program runs only where the C library is at least as new as the newest one it was
linked against, and `ebe bundle` says which that is (`needs glibc 2.34 or newer`). For an
AppImage that runs on most systems, a Steam Deck among them, bundle on an older system or
inside the Steam Runtime (`sniper` has glibc 2.31). An AppImage needs an icon.

`core::app::resource_dir()` is where a program finds its resources wherever it runs: in
`Contents/Resources` of its application, in `share/<program>` of the Linux tree (and of an
AppDir), beside the executable otherwise (an iOS app keeps them there), and in the project's
directory under `ebe run`, so
`resource_dir().join("assets/font.ttf")` works before and after bundling.

## Path dependencies

Declare local package dependencies under `[dependencies]` in `ebe.toml`. Paths are resolved relative to the manifest that declares them:

```toml
[package]
name = "game"
version = "0.1.0"

[dependencies]
geo = { path = "deps/geo" }
raylib = { vendor = true }
```

Import items from a dependency using its declared name (and any sub-packages under its `src/` tree):

```ebe
use geo;
use geo::Point;
use geo::shapes::corner;

fn main() {
    let p = Point { x: 3, y: -4 };
    println("{} {}", p.manhattan(), corner(2));
}
```

Dependency boundaries are strict:

- **Non-transitive:** If `app` depends on `outer` and `outer` depends on `inner`, `app` cannot `use inner;` unless `app` also declares `inner` in its own `[dependencies]`.
- **Encapsulated:** Private items inside a dependency remain private to that dependency, and a dependency cannot import packages from the root project.
- **Diagnostics:** Errors inside a dependency point directly at the dependency's source files and spans.

## Vendor packages

The packages under `vendor/` in the Ebe repository (raylib, SDL3, Dear ImGui, Box3D,
ebegine, wgpu and the rest) come with the compiler. `vendor = true` names one by its
package name, with no checkout of the repository beside the project:

```toml
[dependencies]
ebegine = { vendor = true }
box3d = { vendor = true }
```

`ebe add ebegine --vendor` writes the line. Where the packages are depends on the `ebe`
that builds, in this order:

1. **`EBE_VENDOR`**, an absolute path to a directory of packages (a checkout's `vendor`
   directory, say, to try a change to a package with an installed compiler).
2. **The checkout `ebe` was built from**: an `ebe` built from the repository (`cargo
   build`, `just install`) uses that checkout's `vendor/`, so a change to a package there
   shows in every project at once.
3. **The install**: an `ebe` installed by the install script or unpacked from a release
   archive has them in `vendor/` next to its `bin/` directory.

`ebe doctor` says which one it uses. Vendor packages are not written to `ebe.lock`: they
are the version that comes with the compiler, and installing another compiler moves them
along with it. They depend on each other by `path = "../<name>"`, which resolves to the
same package as a project's `vendor = true`; a project that names one package both by
`vendor = true` and by a `path` to another copy is told so.

## Git dependencies

A dependency can come from a git repository instead of a directory. It names a branch, a
tag or a commit (`rev`), or none for the repository's default branch, and `dir` when the
package is not at the top of the repository:

```toml
[dependencies]
json5 = { git = "https://github.com/someone/ebe-json5", tag = "v1.2.0" }
widgets = { git = "https://github.com/someone/ui", branch = "main", dir = "packages/widgets" }
pinned = { git = "https://github.com/someone/pinned", rev = "3f2c1a9b" }
```

Use a branch when you want updates from it, or use a commit ID (full or an unambiguous
abbreviation) to stay on one revision. The equivalent commands write the source fields
to `ebe.toml`, validate the package, and pin the resolved commit.

```bash
ebe add https://example.com/ebe-ui.git --branch stable --dir packages/widgets
ebe add https://example.com/ebe-data.git --rev 3f2c1a9b
ebe update widgets
```

- **Changing a ref:** Run `ebe add` with the new branch, tag, or commit. Ebe uses the
  selected package's declared name and keeps its dependency feature settings. A failed
  add or update leaves `ebe.toml` and `ebe.lock` as they were.
- **Fetching:** `ebe build`, `run`, `check`, `test` and `doc` fetch what is missing first,
  through the `git` command, into `$EBE_HOME/git` (`~/.ebe/git`): one bare repository for
  each address, and one checkout for each commit, shared by every project. `ebe fetch` does
  only that. The daemon and the editor never fetch: a dependency that is not fetched yet is
  an error in `ebe.toml` that says to run `ebe fetch`, and the editor picks the dependency
  up once it is.
- **`ebe.lock`:** the commit each git dependency was resolved to is written to `ebe.lock`
  next to `ebe.toml`, with a hash of its files. Commit it: every build uses those commits,
  also when the branch has moved on, until the dependency's entry in `ebe.toml` changes or
  the lock file is deleted. Git dependencies of dependencies are pinned in the project's
  lock file too. Use `ebe update [names]` to refresh moving refs without editing the
  manifest. A commit selected by its ID stays fixed.
- **`--offline`** uses only what was fetched before and fails when something is missing;
  **`--locked`** fails when `ebe.lock` would have to change (for CI).
- Git asks for a password only when `ebe` runs in a terminal; under an editor it is told not
  to. A path dependency inside a git dependency is relative to its checkout.

## Dev-dependencies (`[dev-dependencies]`)

Packages that only the package's examples, its tests (`_test.ebe` files) and its doc tests
use go in `[dev-dependencies]`, written as in `[dependencies]` (a `path`, `git` or
`vendor = true`, and `features`):

```toml
[package]
name = "imgui"

[dev-dependencies]
imgui_sdl3 = { vendor = true }     # depends on imgui in turn
```

- The package's own code (`src/`) cannot import a dev-dependency, outside its `_test.ebe`
  files, and a project that depends on the package never gets its dev-dependencies. The
  package's program is built without them.
- A test file's package cannot use a dev-dependency that uses that package: the import closes
  a cycle, as any test's does. Test it from a package the dev-dependency does not use.
- A dev-dependency may depend back on the package itself, as `imgui_sdl3` does on `imgui`
  above: that edge is the package being worked on, not another copy. A dev-dependency may
  even name the package itself (`imgui = { path = "." }`), under its own name; a plain
  dependency on the project itself is an error.
- Packages are told apart by their directory: `vendor = true` and a `path` to the same
  directory are one package, in `[dependencies]` and `[dev-dependencies]` alike. A name in
  both tables has to name the same package in both.
- A git dev-dependency is fetched by `ebe fetch` and pinned in `ebe.lock` like any other.
  The dev-dependencies of the project's dependencies are neither fetched nor read.
- A dev-dependency cannot be `optional`, and features name only `[dependencies]`.

## Features (`[features]`)

A package can have optional parts that a build turns on or leaves out. `[features]` names
them, each with the features it turns on as well, and `default` lists those that are on
unless the build says otherwise:

```toml
[features]
default = ["sound"]
sound = []
editor = ["sound", "imgui/docking"]   # `dependency/feature` turns on a dependency's
online = ["dep:net"]                  # `dep:name` brings in an optional dependency

[dependencies]
imgui = { vendor = true, features = ["tables"], default-features = false }
net = { vendor = true, optional = true }
```

Code asks with `#[cfg(feature = "editor")]` on an item, a field, an enum variant, an item of
an `impl` or a `use`; with `not(..)`, `any(..)` and `all(..)` it combines that with the other
questions `#[cfg]` asks (see [*Calling C*](language/calling-c.md)):

```ebe
#[cfg(feature = "editor")]
use imgui;

#[cfg(all(feature = "editor", not(arch = "wasm32")))]
fn draw_inspector(game: &Game) { .. }

#[cfg(not(feature = "editor"))]
fn draw_inspector(game: &Game) {}
```

- `ebe build`, `run`, `test` and `bundle` take `--features editor,net` (`dependency/name`
  for a dependency's) and `--no-default-features`. A build with other features than the
  defaults keeps a cache of its own under `.ebe`; the daemon and the editor check with the
  defaults, and follow `ebe.toml` when they change.
- A dependency's `default` features are on unless every package that depends on it says
  `default-features = false`; what any of them turns on is on for all of them.
- A dependency with `optional = true` is left out of a build, with its native code and
  with the dependencies only it has, until a feature that is on names it: `dep:name`, or
  one of its features (`name/feature`, in `[features]` or after `--features`). Left out,
  it is no name to `use`, so the code that uses it sits behind `#[cfg(feature = "..")]` of
  the feature that brings it in. A package another package depends on without `optional`
  is part of the build whatever the first says.
- A feature that `[features]` does not declare is an error, in `#[cfg]` and on the command
  line, so a misspelt one does not leave code out without a word.
- **A feature can configure the package's C library too.** `[native.feature_defines]` maps a
  feature to preprocessor definitions that are added as `-D` when it is on:

  ```toml
  [features]
  default = ["x11"]
  x11 = []

  [native]
  sources = ["native/library.c"]

  [native.feature_defines]
  x11 = ["DRIVER_X11=1"]
  ```

  The feature must be declared in `[features]` of the same package; selecting it from a
  project (`features = ["x11"]` on the dependency, or `--features library/x11`) compiles that
  package's C sources with the extra definitions. Without the feature they are not passed,
  so a library can be built with only the drivers a program asks for. The table can also be
  written in a target section such as `[native.linux.feature_defines]`, where its entries
  extend those of `[native.feature_defines]`. A build with different features keeps a native
  archive of its own, so switching back reuses what was compiled before.
- **A feature can also add definitions when it is off, and link frameworks when it is on.**
  `[native.feature_defines_off]` is the counterpart of `[native.feature_defines]` for SDL-style
  macros whose *presence* means a driver is disabled (for example `SDL_HIDAPI_DISABLED=1` when
  `bluetooth` is off). `[native.feature_frameworks]` maps a feature to frameworks passed as
  `-framework` only while it is on, in `[native]` or in a target section such as
  `[native.ios.feature_frameworks]`:

  ```toml
  [features]
  bluetooth = []                     # opt in with --features sdl3/bluetooth

  [native.ios.feature_defines]
  bluetooth = ["SDL_JOYSTICK_HIDAPI=1"]

  [native.ios.feature_defines_off]
  bluetooth = ["SDL_HIDAPI_DISABLED=1"]

  [native.ios.feature_frameworks]
  bluetooth = ["CoreBluetooth"]
  ```

  All three tables take feature names declared in the same package's `[features]`, and all
  three can be written in target sections, whose entries extend the common ones.
- Whether a build is a development build is known only when its code is made, so it is no
  `#[cfg]`: `debug_assertions()` is `true` in a development build and `false` in a
  `--release` one, for code such as `if debug_assertions() { check_invariants(&world); }`.
  A profile can turn it off for a package (see [Profiles](#profiles-profile));
  `development_build()` says whether the program is built with `dev` or a profile that
  inherits from it, whatever its packages say.

## Profiles (`[profile]`)

A build is made with a profile: `dev` unless the command says `--release` (the same as
`--profile release`) or `--profile <name>`. `dev` compiles soonest and checks the most;
`release` optimises. `[profile.<name>]` changes one, or declares a profile of the project's
own, which says what it starts from with `inherits`:

```toml
[profile.dev.package."*"]       # every dependency, and core: but not the project's own code
opt = "speed"

[profile.dev.package.ebegine]   # one dependency, by the name the project imports it as
opt = "speed"

[profile.dev.package.core]
opt = "none"

[profile.profiling]             # `ebe build --profile profiling`
inherits = "release"
opt = "size"
```

| Key | Values | Default |
|---|---|---|
| `opt` | `"none"`, `"speed"` or `"size"`: how much the code generator optimises | `"none"` in `dev`, `"speed"` in `release` |
| `debug_assertions` | `true` or `false`: what `debug_assertions()` says in the code | `true` in `dev`, `false` in `release` |
| `bounds_checks` | `true` or `false`: whether `v[i]` and `v[a..b]` check that they are in range | `true` |
| `inherits` | `"dev"`, `"release"` or another profile of the project's; only in a profile of its own | — |

- What `[profile.<name>]` itself says is for all the code of the build. A table under
  `package` changes it for one package: `."*"` for every dependency and the core library,
  `.core` or `.<dependency>` for one, which wins over `."*"`. The project's own packages
  take what the profile itself says.
- A generic function is built as its own package says, wherever it is used:
  `Vec<Enemy>::push` follows `core`'s setting. `#[optimize(speed | size | none)]` on a
  function wins over its package's `opt`.
- "Debug the game, optimise the engine": a `dev` build with
  `[profile.dev.package."*"] opt = "speed"` keeps the project's code quick to rebuild and easy
  to follow in a debugger, while the engine and the core library run fast. Changing a
  package's setting compiles only that package's code again.
- `bounds_checks = false` takes the checks of indexing and slicing out: an index past the end
  reads or writes memory that is not the value's. `debug_assertions = false` makes
  `debug_assertions()` `false` in that code. Neither changes whether the build is a
  development one: `development_build()` says that, for the whole program, and the debug
  allocator, leak reports and backtraces on panics follow it, so that
  `[profile.dev.package."*"] debug_assertions = false` does not turn them off. For one hot
  loop rather than a whole package, `unchecked { *items.get_unchecked(i) }` reads without
  the check (`get_unchecked_mut` to write).
- Each profile has its own build directory and its own cache under `.ebe`
  (`.ebe/build-variants/<profile>/<backend>`), so switching profiles keeps what each built.
- Only the project's own `ebe.toml` has profiles; those of its dependencies are not read.
  A name under `package` that is not a dependency, `core` or `"*"` is an error, as is a
  profile of the project's own without `inherits`.
- Cranelift optimises little even at `speed`: it inlines nothing. LLVM marks code built with
  `"none"` inside an optimised module so that it is left as written (`optnone`), and never
  inlined; `speed` code inside a module that is otherwise unoptimised is optimised too.

## Native C & Objective-C builds (`[native]`)

The C compiler records the headers it reads, including transitive headers found through
`cflags` or `pkg-config`. Changes to those headers invalidate the cached archive. The headers of a macOS SDK are not checked one by one: the SDK's `SDKSettings.json`, which changes when Xcode replaces the SDK, stands for them.

A project or any path dependency can bundle C (`.c`), C++ (`.cpp`, `.cc`, `.cxx`) and, for macOS and iOS, Objective-C (`.m`) sources directly in `ebe.toml` under `[native]`, with additions for one system under `[native.macos]`, `[native.linux]`, `[native.windows]`, `[native.ios]` and `[native.android]`, additions for the three desktop systems under `[native.desktop]`, for macOS and iOS together under `[native.apple]`, and those for the browser under `[native.emscripten]`. The sections that apply are those of the system the build is for (`--target`), the more general first:

| Built for | Sections, in order |
|---|---|
| macOS | `native`, `native.desktop`, `native.apple`, `native.macos` |
| Linux | `native`, `native.desktop`, `native.linux` |
| Windows | `native`, `native.desktop`, `native.windows` |
| iOS and its simulator | `native`, `native.apple`, `native.ios` |
| Android | `native`, `native.android` |
| the browser | `native`, `native.emscripten` |


```toml
[package]
name = "app"

[native]
sources = ["native/calc.c"]
include = ["native/include"]
defines = ["OFFSET=100"]
cflags = ["-std=c99"]

[native.macos]
sources = ["native/platform_macos.m"]
frameworks = ["OpenGL", "Cocoa", "IOKit"]

[native.linux]
sources = ["native/platform_linux.c"]
libs = ["GL", "m", "pthread", "X11"]
```

### Building for the browser

`ebe build --target wasm32-emscripten` (and `ebe run --target wasm32-emscripten`, which
serves the page on `http://127.0.0.1:8080`; `-- --port N --no-open` change that) compiles
the program to WebAssembly with the LLVM backend and links it with
[Emscripten](https://emscripten.org): the result is `.ebe/web/<profile>/<name>.html` with its
`.js` and `.wasm` (and `.data`, when files are preloaded). It needs the Emscripten SDK:
`emcc` on the `PATH` (`source emsdk_env.sh`), or `EMSDK` pointing at the SDK, or `EMCC` and
`EMAR` naming the tools. The C sources of the packages are compiled with `emcc` and their
`[native.emscripten]` sections apply; `link_args` there are passed to `emcc`, from the
project's directory:

```toml
[native.emscripten]
link_args = ["--preload-file", "assets"]   # files the program opens, under `assets/`
```

Paths in `link_args` are the project's, so a package that other projects depend on cannot
name its own files there. Its JavaScript goes in two fields instead, with paths relative to
the package:

```toml
[native.emscripten]
js_libraries = ["web/lib.js"]   # emcc --js-library: the JavaScript side of functions the package calls
pre_js = ["web/pre.js"]         # emcc --pre-js: runs before the program's own JavaScript
```

A change to either file links the program anew.

`EBE_EMCC_FLAGS` adds flags to every browser link. A browser build keeps its own cache in
`.ebe/web/`, native archives included, and does not use the daemon. Threads, processes,
sockets, signals, terminals and `io::Poller` are not available in the browser;
`vendor/raylib`, `vendor/sdl3` and the packages built on them are (both draw with WebGL),
as are `vendor/raven` (WebGL 2) and `vendor/wgpu` (WebGPU).

### Supported `[native]` fields

| Field | Purpose |
|---|---|
| `sources` | C (`.c`), C++ (`.cpp`, `.cc`, `.cxx`) and, for macOS and iOS, Objective-C (`.m`) source files relative to the package directory, listed one by one. |
| `include` | Header search directories (`-I`), relative to the package directory. |
| `defines` | Preprocessor definitions (`NAME` or `NAME=value`, passed as `-D`). |
| `feature_defines` | A table from feature names to definitions passed as `-D` when that feature is on (see [Features](#features-features)). May also be written in a target section. |
| `feature_defines_off` | The same, for definitions passed when the feature is **off** (for macros whose presence disables something). May also be written in a target section. |
| `feature_frameworks` | A table from feature names to macOS/iOS frameworks passed as `-framework` when that feature is on. May also be written in a target section. |
| `cflags` | Extra flags forwarded to `cc` (`clang` on Windows). A `-std=` flag is given only to sources of its language: `-std=c99` to C, `-std=c++17` to C++. |
| `source_cflags` | A table keyed by exact entries in the effective `sources` list. Flags for the same source accumulate from the common section through the target sections, in the same order as `cflags`. They follow `cflags` on that source's compile command. Unknown source keys are errors. |
| `link_args` | Extra arguments for the linker driver, such as `-Wl,..` options. |
| `js_libraries` | JavaScript libraries of a browser build (`emcc --js-library`), relative to the package directory. Other builds ignore them. |
| `pre_js` | JavaScript put before the program's own in a browser build (`emcc --pre-js`), relative to the package directory. Other builds ignore it. |
| `libs` | System libraries to link (`-l`). |
| `frameworks` | Frameworks of macOS and iOS to link (`-framework`, in `[native.macos]`, `[native.ios]` or, for those both have, `[native.apple]`). |
| `pkg_config` | System libraries looked up with `pkg-config`, which supplies their header directories and linker arguments. It knows the libraries of the machine that builds, so a build for a phone refuses it: keep it in the section of the system that has the libraries. |
| `pkg_config_path` | Directories searched for `.pc` files before those `pkg-config` knows, for libraries installed where it does not look, such as Homebrew's keg-only `openssl@3`. Relative paths are relative to the package directory; directories that do not exist are skipped. |
| `pkg_config_hint` | What the error says when `pkg-config` cannot find the libraries: how to install them. |
| `cargo` | A table, `[native.cargo]` (or `[native.desktop.cargo]` and so on): a Rust crate built with `cargo` as a static library and linked with the package. See below. |
| `java` | Java sources of an Android app, relative to the package directory: files, and directories taken whole. For `[native.android]`. |
| `activity` | The Java class Android starts the app with, by its full name. For `[native.android]`; `vendor/sdl3` and `vendor/raven` name one. |
| `entry` | The C function an iOS app starts in, in place of `main`: it starts the application, which calls `main` once it is up. A program with a package that names one is an app (`ebe bundle`, and `ebe run` installs it); without, it is a program for the shell. For `[native.ios]`; `vendor/sdl3` and `vendor/raven` name one. |
| `plist` | A property list whose entries go into the `Info.plist` of an iOS app, relative to the package directory. For `[native.ios]`. |
| `xcframeworks` | Apple xcframeworks to link, relative to the package directory, for `[native.ios]`: the slice for the device or the simulator is picked, its headers are on the compiler's search path (`#import <Name/Name.h>`) and the framework is linked, with the Swift runtime's directories for frameworks that carry Swift. A static framework's resource bundles go into the app; a dynamic one goes into `Frameworks/` and is signed with it. |
| `xcframeworks_hint` | What the error says when an xcframework is not there: how to get it (large SDKs are often fetched rather than kept in the repository). |
| `gradle` | A table, `[native.android.gradle]`: what only a Gradle build gives an app. `java` (Java sources, as `java` above, compiled only by the Gradle project), `dependencies` (Maven coordinates, `group:name:version`) and `repositories` (Maven repositories beyond Google's and Maven Central: URLs, or directories relative to the package). The exported project (`--export-project`) has them; the package `ebe` makes itself goes without, says so when it is made, and the program finds out at run time that the classes are missing. |

### System libraries through `pkg-config`

Some libraries are installed by the system rather than vendored, and their headers sit in
directories that differ from one distribution to the next. GTK is the usual example:

```toml
[native.linux]
pkg_config = ["gtk+-3.0"]
libs = ["m", "dl"]
```

At build time Ebe runs `pkg-config --cflags gtk+-3.0` and passes the answer to the C compiler
for every source of the package, and `pkg-config --libs gtk+-3.0` and passes that to the
linker. The names are those of the `.pc` files the library's development package installs
(`libgtk-3-dev` on Debian and Ubuntu, `gtk3-devel` on Fedora). A library that is not
installed stops the build with a message that names the package and the library.

`vendor/tls` uses this for OpenSSL: its manifest names the `openssl` library, adds
Homebrew's keg-only `openssl@3` to the search path on macOS, and says in its hint how to
install it on each system:

```toml
[native]
sources = ["native/shim.c"]
pkg_config = ["openssl"]
pkg_config_hint = "install OpenSSL's development files: `brew install openssl@3` on macOS, ..."

[native.macos]
pkg_config_path = ["/opt/homebrew/opt/openssl@3/lib/pkgconfig", "/usr/local/opt/openssl@3/lib/pkgconfig"]
```

`ebe check` and the language server never run `pkg-config`. The `PKG_CONFIG` environment
variable names another program to run in its place, and `PKG_CONFIG_PATH` works as usual.
Builds run in the workspace daemon, which keeps the environment it was started with: after
changing either variable, run `ebe daemon stop`.

### Rust libraries through `cargo`

A package can link a Rust crate that exports a C interface (`#[no_mangle] extern "C"`
functions, as a crate made for C does). `[native.cargo]` names the crate's manifest and its
library:

```toml
[native.desktop.cargo]
manifest = "native/iroh-c-ffi/Cargo.toml"   # relative to the package directory
lib = "iroh_c_ffi"                          # the library cargo makes: libiroh_c_ffi.a
features = []                               # cargo features to turn on
env = []                                    # environment variables the crate reads when built
hint = "iroh is built from Rust source: install Rust from https://rustup.rs"
```

At build time Ebe runs `cargo rustc --lib --release --locked --crate-type staticlib` for the
target the program is built for and links the archive after the package's C archive. The system libraries a
static Rust library needs are those `rustc` reports for it (`--print native-static-libs`), so
the manifest lists none. A `Cargo.lock` must sit next to the crate's manifest, and a crate
inside a directory that holds another Cargo workspace needs an empty `[workspace]` table of
its own.

- The build needs Rust (`cargo`, from the `PATH`, `$CARGO` or `~/.cargo/bin`) and, the first
  time, the crate's dependencies from crates.io. A crate as big as iroh takes minutes to
  build the first time. The archive is then reused until the crate's files, the features,
  the Rust toolchain or `RUSTFLAGS` change.
- `env` names the environment variables the crate reads while it is built, with `env!`,
  `option_env!` or in its build script: an address or a key that a release is built with
  and a development build is not. cargo is given the whole environment either way; naming
  a variable makes its value part of what the archive is built from, so a build with
  another value, or with none, builds the crate anew instead of reusing the archive. A
  build for this machine with the default features runs in the workspace daemon, which
  keeps the environment it was started with (`ebe daemon stop` after changing one); a
  build for a phone, or with other features, runs in the `ebe` that was started.
- cargo's target directory is `.ebe/build/native/<package>-deps-<id>/cargo-target/` in the
  root project. `EBE_CARGO_TARGET_DIR` names one that several projects share.
- A program can link the Rust libraries of several packages. Each archive carries Rust's
  standard library, but one toolchain builds them all, so the linker takes each of its
  objects once. For that to hold the crates are built without link-time optimization
  (`CARGO_PROFILE_RELEASE_LTO=false`), whatever their profiles say. Two crates that export
  the same C symbol still cannot be linked together.
- There is no browser build of a Rust library, so put the table under `[native.desktop]`
  when the package also builds for the browser.
- For a phone cargo cross-compiles: `[native.ios.cargo]` builds the crate for
  `aarch64-apple-ios` (`aarch64-apple-ios-sim` for the simulator) and
  `[native.android.cargo]` for `aarch64-linux-android`. The Rust toolchain needs the
  target's standard library (`rustup target add aarch64-apple-ios aarch64-apple-ios-sim
  aarch64-linux-android`; the build says so when it is missing, and `ebe doctor --target`
  looks). Ebe tells cargo what it uses itself: on iOS the oldest system
  (`IPHONEOS_DEPLOYMENT_TARGET`), with Xcode's SDK found by `rustc` and the `cc` crate; on
  Android the NDK's compiler and archiver for crates that compile C (`CC_<target>`,
  `CFLAGS_<target>`, `AR_<target>`), its driver as the linker, and the NDK's headers for
  crates that read C headers with bindgen (`BINDGEN_EXTRA_CLANG_ARGS_<target>`). The archive
  is built anew when the kit or the oldest system changes.

### Cached static archives

Ebe compiles each package's native sources into a static archive (`.a`; on Windows a `.lib`, made with `llvm-lib` unless `AR` names another archiver) stored under `.ebe/build/native/` in the root project (never mutating dependency directories). The archive is fingerprinted from its C/ObjC sources, included headers, and manifest flags, and is only rebuilt when one of those inputs changes. The sources of every package that needs building are compiled side by side in one pool, and the compiler runs in the package's directory, so where `ebe` was started does not matter. The daemons of different builds of `ebe` share these archives: each package's directory is locked while its archive is checked and built, so the first daemon compiles it and the others wait and reuse it.

## Passing structs to C by value

`extern "C"` declarations can take and return scalars, `bool`, pointers, references, and **by-value `#[copy]` structs** laid out identically to C on `arm64` and `x86-64` (macOS and Linux):

```ebe
#[copy]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[copy]
pub struct Vector2 {
    pub x: f32,
    pub y: f32,
}

extern "C" {
    fn DrawCircleV(center: Vector2, radius: f32, color: Color);
}
```

See the [Calling C section of the Language Reference](language/calling-c.md) for the exact C ABI rules and supported field shapes.

## Real-world example: vendored `raylib`

The repository ships a complete vendored `raylib` 6.2 package in `vendor/raylib/`:

- `vendor/raylib/ebe.toml` lists the unmodified C sources (`rcore.c`, `rshapes.c`, `rtextures.c`, `rtext.c`, `rmodels.c`, `raudio.c`), macOS Objective-C GLFW wrapper (`rglfw_macos.m`) with Cocoa/OpenGL/CoreAudio frameworks, and Linux X11/GL libraries.
- `vendor/raylib/src/ffi.ebe`, `structs.ebe` and `enums.ebe` declare all of `raylib.h` and `rlgl.h` under their C names (759 functions, every struct laid out as in C, the enumerations as constants). They are generated from `native/api/raylib_api.json` and `rlgl_api.json`, raylib's own description of its headers, by `crates/ebe-engine/tests/raylib_bindings`; a test compares every struct with what the C compiler makes of `raylib.h`.
- The other files are safe snake_case functions over them: the window, drawing, input and gamepads, images, textures, render textures and nine-patches, fonts, 3D (cameras, shapes, billboards, meshes, materials, models), shaders, audio, collisions, and vector, quaternion and matrix math with operators, written in Ebe. See [`vendor/raylib/README.md`](../vendor/raylib/README.md).
- The first build compiles `raylib` once into a cached archive; every subsequent Ebe edit skips C compilation and relinks instantly.

## Real-world example: vendored `libui`

`vendor/libui/` binds [libui](https://github.com/andlabs/libui), a native GUI toolkit, and
`vendor/libui/examples/ledger/` is a small expense tracker written with it. Where raylib is only ever
called, libui calls back: a button click, a redraw and every cell a table shows are C calling
an Ebe function.

- `vendor/libui/ebe.toml` lists libui's sources by name: the common C files, the Objective-C
  ones under `[native.macos]` with the `Foundation` and `AppKit` frameworks, the GTK ones
  under `[native.linux]` with `pkg_config = ["gtk+-3.0"]`, and the C++ ones under
  `[native.windows]`, with the Windows libraries they use and `link_args` that embed the
  common controls' manifest in the program.
- `vendor/libui/src/ffi.ebe` declares the C functions. A callback parameter is written as a
  function pointer type, `fn uiButtonOnClicked(b: *u8, f: fn(*u8, *u8), data: *u8)`, and the
  compiler checks that C can call a function of that type.
- The wrappers take closures: `button.on_clicked(|| ..)`. The package moves the closure to
  the heap, passes its address as libui's `void *data`, and registers a named function that
  calls it. [C calling Ebe](language/calling-c.md#c-calling-ebe) describes the pattern.
- An area's drawing functions and a table model's data functions get no `data` argument,
  only the address of the table of function pointers. That table is the first field of a
  larger heap value which also holds the closures, so its address is theirs too.
- The rest of `vendor/libui/src/` is one file per group of controls; see
  [`vendor/libui/README.md`](../vendor/libui/README.md).

```bash
cd vendor/libui
ebe run --example ledger
```

## Real-world example: vendored Dear ImGui

[Dear ImGui](https://github.com/ocornut/imgui) is C++, and it needs a backend to open a window
and draw. It comes as three packages:

- `vendor/imgui` builds ImGui and the C API that
  [dear_bindings](https://github.com/dearimgui/dear_bindings) generates for it (`dcimgui.cpp`),
  with `cflags = ["-std=c++17", "-fno-exceptions", "-fno-rtti"]`. Programs are linked by the
  C compiler driver, which leaves the C++ runtime out, so the manifest names it:
  `libs = ["c++"]` under `[native.macos]`, `libs = ["stdc++", "m"]` under `[native.linux]`.
- `vendor/imgui_raylib` depends on `imgui` and `raylib` and compiles
  [rlImGui](https://github.com/raylib-extras/rlImGui) against both of their headers, with
  include paths that leave the package: `include = ["../imgui/native/imgui",
  "../raylib/native/raylib/src"]`. Its archive is linked before theirs, as a dependent's
  always is.
- `vendor/imgui_glfw` builds GLFW and ImGui's own GLFW and OpenGL 3 backends, and gives a
  program a window of its own.

The declarations in `vendor/imgui/src/sys/ffi.ebe` are not written by hand: a generator in
the compiler's tests reads dear_bindings' description of the API (`dcimgui.json`) and writes
every function, struct and enumeration, and a test compiles a C program to check that every
struct has the size, alignment and field offsets in Ebe that it has in C. The rest of
`vendor/imgui/src/` wraps the functions programs use with `str` labels, `&mut` values and
constants; see [`vendor/imgui/README.md`](../vendor/imgui/README.md).

```bash
cd vendor/imgui_glfw          # a file browser, on imgui_glfw
ebe run --example explorer
cd ../imgui_raylib            # a particle fountain with a control panel, on imgui_raylib
ebe run --example particles
```

## Real-world example: vendored SDL 3

[SDL](https://libsdl.org) is the largest of the vendored libraries: 250 to 310 C (and, on macOS,
Objective-C) files depending on the system, with a configuration header SDL's own build
writes for each system. `vendor/sdl3` builds it with nothing but `[native]`:

- The sources each system compiles are those of SDL's CMake build, read from its
  `compile_commands.json` on macOS, Linux and Emscripten and from its Visual Studio project
  on Windows. What all systems compile is in `[native]`, what the three desktops share in
  `[native.desktop]`, the rest in each system's section.
- The configuration headers CMake wrote are committed, one directory per system, and each
  system's section puts its directory on the include path (`include =
  ["native/config/linux"]`), so `#include "SDL_build_config.h"` finds the right one. The
  driver and renderer macros that a program may choose are not in them: `[features]` declares
  one per driver and one for rendering, `[native.feature_defines]` gives the definitions each
  adds, and `default` turns on all of them. A project that selects them with
  `default-features = false` and `features = ["video-x11", "render"]`, or with
  `--features sdl3/video-x11,sdl3/render`, gets its own C archive for that choice; see
  [`vendor/sdl3/README.md`](../vendor/sdl3/README.md).
- On Linux SDL opens X11, Wayland, ALSA, PulseAudio and udev while the program runs, so the
  manifest links only `m dl pthread rt` and building needs only their headers; Wayland's
  protocol code, which SDL's build generates with `wayland-scanner`, is committed too.
- macOS adds `cflags = ["-fobjc-arc"]` for SDL's Objective-C and fifteen frameworks.
- The browser section adds `-sASYNCIFY` to the link, so that a program's `while` loop can
  give the page its turn, and a C file of the package's own that waits for the page's next
  frame when the program presents one.
- iOS shares 52 files and ten frameworks with macOS in `[native.apple]` and adds UIKit's in
  `[native.ios]`, with the configuration CMake wrote for iOS (one serves the devices and
  the simulator). An iOS app does not start in `main`: `entry = "ebe_ios_entry"` names a
  function of the package's own (`native/shim/ios.m`) that hands `main` to `SDL_RunApp`,
  so a program's `fn main` and its loop are the same on a phone, and `plist` names SDL's
  scene delegate for the app's `Info.plist`.
- Android has a Java half: SDL's activity and the classes it uses, unmodified from the
  same release, with an `EbeActivity` over them. `java` and `activity` in
  `[native.android]` name them, `ebe bundle` compiles them into the app, and the program
  is linked as the library the activity loads (`link_args` keeps `JNI_OnLoad`, which Java
  calls and nothing in the program does).

The declarations are generated: a test describes SDL's headers with clang
(`-Xclang -ast-dump=json`, and a C program that prints the value of every constant macro)
into `native/api/sdl3_api.json`, and a generator turns that into `src/sys/ffi.ebe` (1200-odd
functions and every struct, a union as its bytes, a struct SDL keeps to itself as a typed
handle) and `src/enums.ebe` (the constants without `SDL_`). Another test compares every
struct's layout in Ebe with C's. The rest of `vendor/sdl3/src/` wraps windows, the renderer,
events, input, gamepads and audio; see [`vendor/sdl3/README.md`](../vendor/sdl3/README.md).
`vendor/sdl3_image`, `vendor/sdl3_ttf` (with FreeType) and `vendor/sdl3_mixer` are built and
generated the same way, their declarations naming SDL's types as `sdl3::sys::SDL_Surface`, and
`vendor/imgui_sdl3` runs Dear ImGui in an SDL window.

```bash
cd vendor/imgui_sdl3     # a drawing program on all of them
ebe run --example sketch
ebe run --example sketch --target wasm32-emscripten   # the same in the browser
ebe run --example sketch --target ios-sim             # and as an app in the iOS simulator
ebe run --example sketch --target android             # and on an Android phone or emulator
```

## Real-world example: vendored iroh

[iroh](https://iroh.computer) is written in Rust; its C library,
[`iroh-c-ffi`](https://github.com/n0-computer/iroh-c-ffi), is a crate that exports blocking C
functions over opaque handles. `vendor/iroh` carries the crate's sources with its
`Cargo.lock` and builds it with `[native.desktop.cargo]` (see *Rust libraries through
`cargo`* above): the first build of a project that uses it runs cargo, which fetches iroh's
dependencies and takes a minute or more, and later builds reuse the archive. The system
libraries come from what `rustc` reports for the archive, so the manifest names none.

The declarations of `iroh::sys` are written by hand from the crate's header, `irohnet.h`:
handles are typed pointers (`*sys::Endpoint_t`), the crate's `#[repr(C)]` structs are
`#[copy]` structs passed by value (`EndpointAddr_t` goes to `endpoint_connect` whole), and
result enums are `u8` constants. Tests check that every function of the header is declared
and that each struct is laid out as C lays it out. The safe layer takes the shape of the Rust
crate (`Endpoint::builder().alpn(ALPN).bind()?`, `endpoint.connect(addr, ALPN)?`,
`iroh::protocol::Router`) with blocking calls in place of `async` ones; what the C API leaves
out, and how the rest maps, is in [`vendor/iroh/README.md`](../vendor/iroh/README.md).

```bash
cd vendor/iroh
ebe run --example echo -- accept                     # prints a ticket
ebe run --example echo -- connect <ticket> "hello"   # from another machine, or another terminal
```

## Real-world example: vendored wgpu

`vendor/wgpu` is [WebGPU](https://www.w3.org/TR/webgpu/), and the one vendored library with
two implementations behind one C header. On the desktop it is [wgpu](https://wgpu.rs)
through its C library, [wgpu-native](https://github.com/gfx-rs/wgpu-native), a Rust crate
built with `[native.desktop.cargo]` as iroh is, and with `[native.ios.cargo]` and
`[native.android.cargo]` for phones (Metal there, Vulkan and OpenGL ES here). wgpu cannot be
built for Emscripten, so in a
browser the same `webgpu.h` is the browser's own WebGPU through Dawn's emdawnwebgpu: one C++
file, compiled as C++20 under `[native.emscripten]`, and four JavaScript libraries the
package names with `js_libraries`:

```toml
[native.desktop.cargo]
manifest = "native/wgpu-native/Cargo.toml"
lib = "wgpu_native"
hint = "the wgpu package is built from Rust source, and its build reads C headers with libclang: ..."

[native.emscripten]
sources = ["native/emdawnwebgpu/webgpu/src/webgpu.cpp"]
include = ["native/emdawnwebgpu/webgpu/include"]
cflags = ["-std=c++20", "-fno-exceptions"]
js_libraries = ["native/emdawnwebgpu/webgpu/src/library_webgpu_enum_tables.js", "..."]
link_args = ["-sASYNCIFY"]
```

The two headers are the same standard at different dates. The declarations are generated
from both, as SDL's are from one: what the headers declare alike is declared once in
`wgpu::sys`, and what only one has, or what differs (how a surface is made from a window,
wgpu's extensions in `wgpu.h`), is declared for its side with `#[cfg(arch = "wasm32")]` or
its opposite. A test lists the differences it knows and fails when an update of either side
adds one; another reads wgpu-native's sources for the functions it leaves unimplemented,
which end the program when called, and checks that the package calls none.

WebGPU answers requests through callbacks, and in a browser the answer comes only once the
program has let the page run. The safe layer makes them ordinary calls,
`instance.request_adapter(&options)?`, by waiting: on the desktop the callback has run by the
time the C call returns, and in a browser the package sleeps through Emscripten's ASYNCIFY
until it has. The rest takes the shape of Rust's wgpu; the mapping, the errors and what the
browser does differently are in [`vendor/wgpu/README.md`](../vendor/wgpu/README.md).
`vendor/wgpu_sdl3` makes the surface of an SDL window, from the handle SDL has for it on each
system.

```bash
cd vendor/wgpu_sdl3
ebe run --example triangle                              # needs Rust and libclang the first time
ebe run --example triangle --target wasm32-emscripten   # the same in a browser with WebGPU
```

## Real-world example: vendored Tracy

`vendor/tracy` is the client of the [Tracy profiler](https://github.com/wolfpld/tracy) 0.15.0,
a C++ library with a C API (`TracyC.h`). Its manifest compiles a single file,
`TracyClient.cpp`, which includes the rest of the client, under `[native.desktop]` with
`defines = ["TRACY_ENABLE", "TRACY_NO_CRASH_HANDLER"]` and links the C++ runtime per system.
The browser takes neither the desktop nor the host's section, so `[native.emscripten]`
compiles a C file of empty functions with the same names instead, and `tracy::ENABLED`, the
constant every wrapper checks, is false there through `#[cfg(arch = "wasm32")]`.

The safe layer leans on two language features. `tracy::zone(name)` is `#[track_caller]`, so
`caller_location()` gives the file and line Tracy shows for the zone, and the `Zone` it
returns ends the zone in its `Drop`; a null raw-pointer field keeps a `Zone` from being sent
to another thread, since Tracy ends a zone on the thread that began it. The names Tracy needs
at a fixed address (plots, frames) are interned in a `static` `Mutex<Map<str, usize>>`.

```bash
cd vendor/tracy
ebe run --example demo          # then connect the Tracy 0.15 GUI to it
```
