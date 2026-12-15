# Editor and LSP setup

This guide shows how to connect Zed, VS Code or any other editor that speaks the Language
Server Protocol (LSP) to Ebe, and how to format code with `ebe fmt`. The language server
runs in the same per-workspace daemon as the compiler.

## Build the extensions

The repository contains a Zed extension in `editors/zed/` and a VS Code extension in
`editors/vscode/`. To build both, run this from the repository root:

```bash
just build-extensions
```

Each section below also gives the command that builds one extension.

## Zed extension

1. Make sure `ebe` is installed and on your `PATH` (see [Getting started](getting-started.md)).
2. Build the extension with `just build-zed`. It writes `editors/zed/extension.wasm` and
   needs the `wasm32-wasip2` Rust target (`rustup target add wasm32-wasip2`).
3. Open Zed's command palette and run **zed: install dev extension**.
4. Select the `editors/zed` directory of your Ebe checkout. Zed builds the Tree-sitter
   grammar during installation.

For semantic highlighting from the compiler, enable semantic tokens in your Zed
`settings.json`. The tokens come from `ebe-sema` and tell apart types, functions, methods,
enum variants, fields and local variables.

```json
{
  "languages": {
    "Ebe": {
      "semantic_tokens": "combined"
    }
  }
}
```

The extension uses the `tree-sitter-rust` grammar for structural editing (brackets,
indentation, outlines, comments). The language server provides the exact semantic tokens.

Ebe does not have its own Tree-sitter grammar yet. The Rust grammar does not understand
syntax that Rust does not have: `defer`, `unchecked { .. }`, pointer types such as `*u8`,
mutable slices `[mut T]` and closure types. Indentation and the outline can be wrong around
such code, and these keywords get their color only from the semantic tokens. The outline
lists structs, enums, traits, impls, functions, constants, statics and type aliases.

### Choose the target and features in Zed

By default, Zed follows the target and features of the workspace's most recent `ebe run`,
`ebe build` or `ebe bundle`. To pin Zed to one configuration, add this to the project's
`.zed/settings.json` and restart the language server:

```json
{
  "lsp": {
    "ebe": {
      "settings": {
        "configuration": {
          "target": "ios-sim",
          "features": ["editor"],
          "noDefaultFeatures": true
        }
      }
    }
  }
}
```

A field you leave out uses its default: the host target, and the manifest's default
features. Set `configuration` to `null` to follow builds again.

You can also see and change the configuration that editors follow from the command line.
Run these in the project directory:

- `ebe lsp current` prints the configuration editors follow in this workspace.
- `ebe lsp select [target] [--features <names>] [--no-default-features]` changes it
  without building.

## VS Code extension

The VS Code extension starts `ebe lsp`, like the Zed extension, and adds commands that run
the CLI.

1. Make sure `ebe` is installed and on your `PATH`, or set the `ebe.path` setting to its
   location.
2. Build and install the extension:

   ```bash
   cd editors/vscode
   npm ci
   npm run package
   code --install-extension ebe-0.1.0.vsix
   ```

   `just build-vscode` runs the first three commands.

To work on the extension itself, open `editors/vscode` in VS Code and press F5.

Semantic highlighting is on by default for Ebe files. A TextMate grammar colors files
before the server has responded, and files that are outside any project.

`ebe lsp` serves the project that contains its working directory, so the extension runs
one server per `ebe.toml`. A server starts when you open the first file of its project.
Each file goes to the server of its nearest `ebe.toml`, the same project the `ebe` CLI
would choose. A folder that holds many projects, like the repository's `examples/`, works
without configuration. A file with no `ebe.toml` above it gets highlighting only.

The Ebe item in the status bar shows the target and features that the server checks the
code for. By default it follows the project's most recent `ebe run`, `ebe build` or
`ebe bundle`. To pin a target and features, or to follow builds again, click the item or run
**Ebe: Select LSP Configuration**.

| Setting | Default | Description |
|---|---|---|
| `ebe.path` | `""` | The `ebe` executable. Empty means look it up on `PATH`. |
| `ebe.trace.server` | `off` | Logs LSP traffic (`messages` or `verbose`) to the "Ebe Trace" output channel. |
| `ebe.lsp.configuration` | `null` | Pins the server to a target and features, with an object such as `{"target":"ios-sim","features":["editor"],"noDefaultFeatures":true}`. With `null`, the server follows recent builds. |
| `ebe.build.backend` | `""` | The `--backend` for Build and Run: `cranelift` or `llvm`. |
| `ebe.testCodeLens` | `true` | Shows the code lenses for tests, doc tests and examples. |

The language server finds the tests and examples, and names them the way `ebe test` and
`ebe run --example` do. The lenses are:

- **Run test**, above each `#[test]` function, runs that test alone
  (`ebe test --exact package::name`).
- **Debug** builds the test and starts it under
  [CodeLLDB](https://marketplace.visualstudio.com/items?itemName=vadimcn.vscode-lldb), with
  breakpoints in Ebe source.
- **Run doc test**, at each example of a doc comment, runs `ebe test --doc --exact`.
- **Run example**, above the `fn main` of an example, runs `ebe run --example`.

The extension adds these commands:

- **Ebe: Run**, **Ebe: Build** and **Ebe: Check** run `ebe run`, `ebe build` or `ebe check`
  for the project of the active file. They run as tasks, so compiler errors appear in the
  Problems panel. Run is also on the editor's Run button.
- **Ebe: Watch (Run, and Restart on Changes)** runs `ebe watch` as a background task. The
  program is rebuilt and restarted whenever a file changes, and the Problems panel shows
  the errors of the latest build.
- **Ebe: Watch with Hot Patches (Change the Running Program)** runs `ebe watch --hot`,
  which patches the running program where it can.
- **Ebe: Test** runs `ebe test`, and asks for an optional name filter.
- **Ebe: Select LSP Configuration** pins the server of the active file's project to a target
  and features, or lets it follow builds again.
- **Ebe: Fetch Git Dependencies** runs `ebe fetch` for the active file's project and reads
  the manifests again. It is also the quick fix for a dependency in `ebe.toml` that is not
  fetched yet.
- **Ebe: Show Memory Layout**, also in the editor's context menu, shows the type at the
  cursor with its fields drawn to scale, the padding between them, and the field order that
  takes the fewest bytes.
- **Ebe: Focus Dataflow Slice** starts from the variable at the cursor. It dims the code
  that the variable's value neither comes from nor flows into, and marks where the value is
  moved and dropped. **Ebe: Clear Dataflow Slice** removes the marks.
- **Ebe: Inspect Workspace in Browser** runs `ebe inspect --serve --open` for the project.
- **Ebe: Restart Language Server** and **Ebe: Show Output**.

The same commands are available as `ebe` tasks for `tasks.json`:

```json
{
  "version": "2.0.0",
  "tasks": [
    { "type": "ebe", "command": "run", "release": true, "problemMatcher": ["$ebe"] }
  ]
}
```

To format on save, add this to your settings:

```json
{
  "[ebe]": { "editor.formatOnSave": true }
}
```

## Other editors (`ebe lsp`)

Any editor with an LSP client (Neovim, Helix, Emacs) can connect by starting `ebe lsp` in a
directory that contains `ebe.toml`. The server talks over standard input and output.

- **Command:** `ebe lsp`
- **File extension:** `.ebe`
- **Root marker:** `ebe.toml`

`ebe lsp` is a small bridge that forwards requests to the workspace's long-running daemon.
If the daemon stops (after `ebe daemon stop`, for example), the bridge starts a new one,
sends it the files the editor has open, and continues. The server analyzes unsaved editor
buffers in memory. It writes no temporary files and does not change the cache.

The server also starts when `ebe.toml` cannot be read. The error is then a diagnostic in
`ebe.toml`, and the sources are checked as a project without dependencies. The server reads
the manifest again as soon as it changes on disk. In a directory with no `ebe.toml` in it or
above it, `ebe lsp` completes the handshake, offers nothing, and shows a message that
explains why. It serves a project created later once the editor starts it again.

Going to a definition in the core library opens the compiler's own copy, in the compiler's
cache directory. These files are read-only, and the compiler checks them when a daemon
starts. Changes typed into such a buffer have no effect on how the project is checked.

### Client options

A client can describe what it supports in the `initializationOptions` of `initialize`:

```json
{
  "clientCommands": ["ebe.runTest", "ebe.debugTest", "ebe.runExample", "ebe.runDocTest", "ebe.fetchDependencies"],
  "codicons": true
}
```

`codicons` allows titles to start with an icon in VS Code's `$(name)` form.

`clientCommands` lists the commands that the client runs itself. The server sends only the
code lenses whose command is listed, and none to a client that lists none:

| Command | Arguments |
|---|---|
| `ebe.runTest`, `ebe.debugTest` | The project's directory and the name of the test. |
| `ebe.runExample` | The project's directory and the example. |
| `ebe.runDocTest` | The project's directory and the doc test. |
| `ebe.fetchDependencies` | The project's directory. |

Without `ebe.fetchDependencies` in the list, the fetch quick fix uses `ebe.fetch`, a command
that the server announces and runs. With it, the quick fix uses the client's command, and
the server announces no command. The client then sends `workspace/executeCommand` with
`ebe.fetch` to the server of that project. Use this in an editor that runs one server per
project in one process, where each server would otherwise register the same command.

### Supported LSP features

| Feature | Notes |
|---|---|
| Diagnostics | Live syntax, name resolution, type, exhaustiveness and move-checking errors and warnings, with document versions for open buffers. A diagnostic that tools may act on has a code (`unknown-name`, `not-mut` and others, listed in [the codes](getting-started.md#diagnostics-for-tools)). Notes are sent as related information. Unused and unreachable code is marked as unnecessary. |
| Quick fixes | Code actions that fix a diagnostic. See [Quick fixes](#quick-fixes). |
| Refactorings | *Reorder fields to save N bytes* (`refactor.rewrite`), with the cursor on the name of a struct that another field order would make smaller. Each field moves with its comments and attributes. Not offered where the [order is fixed](language/memory-layout.md#padding-the-compiler-warns-about). |
| Hover | Shows inferred types, item signatures and [memory layout](language/memory-layout.md): the offset and size of every field of a struct or an enum, its padding, and the field order with the least padding. A field shows its offset. A variable, constant, static or type alias shows the size of its type. |
| Type layout (`ebe/typeLayout`) | A request specific to Ebe. It takes a `TextDocumentPositionParams` and returns the layout of the type at that position as the JSON of `ebe inspect layout --format json`, or `null`. VS Code uses it for **Ebe: Show Memory Layout**. |
| Go to definition | Navigates across local packages, `[dependencies]` and the embedded `core/` sources. |
| Go to type definition | Jumps from a value, including a local variable, to the declaration of its type. |
| Semantic tokens | Classifies tokens with the compiler's own analysis. |
| Document formatting | Uses `ebe-fmt`, the same formatter as `ebe fmt`. |
| Completion | See [Completion](#completion). |
| Signature help | Shows the function being called and the argument the cursor is on. |
| Inlay hints | See [Inlay hints](#inlay-hints). |
| Document symbols | The outline of a file: functions, constants, structs with their fields, enums with their variants, traits with the methods they declare, and each `impl` block with its methods, named as it is written (`impl Shape for Circle`). |
| References | Every use of a function, type, constant, field, variant or variable across the project. For a method that a trait declares, this includes the methods that implement it and the calls of any of them. For a method of an impl, it includes the uses of the trait's method, which may be calls of it. |
| Workspace symbols | The project's functions, types, traits, constants, fields and variants, matched by the letters of their names in order (`sq` finds `Square`). Each result shows its package, and for a field, a variant or a method its type, trait or impl (`shapes::Shape for Circle`). Dependencies and the core library are not searched. |
| Call hierarchy | The project's functions that call a function, and those it calls. A call through a type parameter or a `dyn` value is a call of the method the trait declares, which leads to the methods of the impls. Destructors that run on a drop, functions passed as values and statics that are read are not listed as calls. Calls into the core library and dependencies are not shown. |
| Type hierarchy | The traits that a type implements, and the types that implement a trait. |
| Code lens | **Run test** and **Debug**, **Run doc test**, and **Run example**, for clients that list the commands in [`initializationOptions`](#client-options). |
| Dataflow slice (`ebe/slice`) | A request specific to Ebe. It takes a `TextDocumentPositionParams` with a `direction` (`backward`, `forward` or `both`). For the variable at that position, it returns the ranges of the code its value comes from and flows into, and where it is moved and dropped, or `null`. VS Code uses it for **Ebe: Focus Dataflow Slice**. |
| Go to implementation | From a trait to its impls, from a trait's method to the methods of its impls, and from a type to the impls of traits for it. |
| Document highlight | Every place in the file where the symbol at the cursor appears. The declaration is marked as a write. |
| Folding and selection ranges | Folding for blocks and lists that span several lines, for the `use` lines at the top of a file and for runs of comments. "Expand selection" steps outward through the syntax tree. |
| Rename | See [Rename](#rename). |
| Organize imports | Sorts contiguous groups of `use` statements and keeps commented and attributed imports. |

#### Quick fixes

The language server offers these code actions:

- import a name or a trait (`use core::Cell;`)
- add `mut`, or remove a `mut` that is not needed
- rename an unused variable to `_x` (`Point { x: _x }` in a field pattern)
- remove an unused import
- add the missing arms of a `match`, each as `todo()`
- reorder the fields of a struct when the compiler warns about its padding
- fetch Git dependencies that are not fetched yet (the `ebe.fetch` command, or the client's
  `ebe.fetchDependencies` described in [Client options](#client-options))

#### Completion

After `.`, the server offers the fields and methods of the value, also in a buffer that does
not parse yet. This includes:

- fields and methods reached through references, `Box` and other types that implement
  `Deref`
- the methods of the trait, for a `dyn` value
- the methods of the bounds, for a value whose type is a type parameter

After `::` it offers items. In other places it offers what fits there:

- in a struct literal or a struct pattern, the fields not written yet
- in a `use`, the packages and items that can follow
- in an `impl` of a trait, the methods that are still missing
- elsewhere, the names in scope, nearest first: variables, the file's package and imports,
  the prelude, keywords, built-in functions

The compiler's intrinsics (`atomic_..`, `simd_..`) are listed only after you type the start
of one. Nothing is offered inside a string or a comment. In a project source file, typing at
least two characters of a name can also suggest public items from available packages and
insert their `use`.

#### Inlay hints

The server shows two kinds of inlay hint:

- The type of a variable whose type is not written (`let names: Vec<str>`).
- The name of the parameter an argument is for, when the argument does not already show
  it. There is no hint for an argument named like its parameter (`width` or `size.width`
  for `width`), for a parameter whose name is one letter or starts with `_`, or for the
  only argument of a method.

#### Rename

Clients that support prepare-rename can check whether the selected symbol can be renamed
before they ask for a new name. A rename updates the project's resolved references. It is
rejected if it would cause a name collision, change what a name refers to, or add new
errors. References that are already unresolved may be missed.

A method that a trait declares is renamed together with the methods that implement it and
their calls, from any of them. Names from `core` or from a dependency cannot be renamed, and
neither can a method that implements a trait declared there.

## Formatting (`ebe fmt`)

`ebe fmt` formats `.ebe` files in a single fixed style:

```bash
# Format every .ebe file under src/ and examples/
ebe fmt

# Check formatting in CI (exits with status 1 if any file would change)
ebe fmt --check

# Format specific files
ebe fmt src/main.ebe src/store/store.ebe
```

`ebe fmt` normalizes indentation and spacing, puts each statement on its own line, and
splits blocks that hold several statements over several lines. It keeps the line breaks
you added elsewhere. One run is enough: `ebe fmt --check` passes right after `ebe fmt`. The
compiler accepts a byte order mark at the start of a file, and `ebe fmt` removes it.
