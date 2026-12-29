# Packages, dependencies and native C

This guide covers how an Ebe project is organized, how it uses other projects' code, how
it is shipped as an app, and how it builds C, C++, Objective-C and Rust libraries from
`ebe.toml`. It is for a programmer who sets up a project or wraps a native library.

## Projects, packages and dependencies

A **project** is a directory that contains an `ebe.toml` manifest and a `src/` directory.
The manifest's `[package]` table names the project, and the program that the project
builds has that name. Commands such as `ebe build` and `ebe run` work on the project that
contains the current directory.

A **package** is a directory of `.ebe` files under `src/`. All files of a package share
one namespace and see each other's items without imports. Items are private to their
package unless they are marked `pub`, and a file imports another package with `use`. The
project's `src/` directory itself is the root package, which holds `fn main`.

A **dependency** is another project whose packages this project uses. The project declares
it under `[dependencies]` in `ebe.toml`, by a path, a Git address or `vendor = true` for a
package that comes with the compiler. Code imports the dependency by its declared name,
and the packages of its `src/` directory as paths below that name.

## The pages of this guide

1. [Project layout](packages-and-native/layout.md): the files of a project, several
   programs (`[bin]`), example programs (`[example]`) and shared libraries (`[lib]`).
2. [Dependencies, features and profiles](packages-and-native/dependencies.md): path,
   vendor and Git dependencies, `ebe.lock`, dev-dependencies, features (`[features]`) and
   profiles (`[profile]`).
3. [Shipping a program](packages-and-native/shipping.md): application metadata
   (`[metadata]`), icons, cooking assets (`[assets]`), `ebe bundle`, signing for an iPhone, Android packages, Xcode and
   Gradle projects, and building for the browser.
4. [Native code](packages-and-native/native.md): `[native]` for C, C++ and Objective-C,
   system libraries through `pkg-config`, Rust libraries through `[native.cargo]`, link
   arguments, cached archives, structs passed to C by value, and worked examples from the
   vendored packages.

[Building for iPhone and Android](mobile.md) starts from the phone targets, and
[Calling C](language/calling-c.md) covers the language side of calling native code.
