# Editor & LSP Setup

Connect Zed, VS Code or any LSP-compatible editor to Ebe's unified compiler/LSP daemon and configure `ebe fmt`.

## Zed extension

The repository ships a ready-to-use Zed extension under `editors/zed/`.

1. Make sure `ebe` is installed and available on your `PATH` (see [Getting Started](getting-started.md)).
2. Open Zed's command palette and run **zed: install dev extension**.
3. Select the `editors/zed` directory from your checkout of `ebe`.

For compiler-accurate semantic highlighting (distinguishing types, functions, methods, enum variants, fields, and locals directly from `ebe-sema`), enable semantic tokens in your Zed `settings.json`:

```json
{
  "languages": {
    "Ebe": {
      "semantic_tokens": "combined"
    }
  }
}
```

The extension uses the `tree-sitter-rust` grammar for structural editing (brackets, indentation, outlines, comments) while the language server provides exact semantic tokens.

## VS Code extension

The repository also ships a VS Code extension under `editors/vscode/`. It starts `ebe lsp` like the Zed extension, and adds the CLI's commands.

1. Make sure `ebe` is installed and available on your `PATH`, or point the `ebe.path` setting at it.
2. Build and install the extension:

   ```bash
   cd editors/vscode
   npm ci
   npm run package
   code --install-extension ebe-0.1.0.vsix
   ```

To work on the extension itself, open `editors/vscode` in VS Code and press F5.

Semantic highlighting is on for Ebe files by default. A TextMate grammar colours files before the server has answered, and files outside any project.

`ebe lsp` serves the project around its working directory, so the extension runs **one server per `ebe.toml`**. The server starts when you open the first file of that project, and each file goes to its nearest `ebe.toml`, just as the `ebe` CLI would pick. A folder holding many projects, like this repository's `examples/`, works without configuration.

| Setting | Default | Description |
|---|---|---|
| `ebe.path` | `""` | The `ebe` executable. Empty means look it up on `PATH`. |
| `ebe.trace.server` | `off` | Log LSP traffic (`messages` or `verbose`) to the "Ebe Trace" output channel. |
| `ebe.build.backend` | `""` | `--backend` for Build and Run: `cranelift` or `llvm`. |
| `ebe.testCodeLens` | `true` | Show **Run test** and **Debug** lenses above each `#[test]` function. The language server finds the tests, with the names `ebe test` gives them; **Run test** runs that test alone (`ebe test --exact package::name`), and **Debug** builds it and starts it under [CodeLLDB](https://marketplace.visualstudio.com/items?itemName=vadimcn.vscode-lldb), with breakpoints in Ebe source. |

The extension adds these commands:

- **Ebe: Run**, **Ebe: Build**, **Ebe: Check**: run `ebe run`, `ebe build` or `ebe check` for the active file's project. They run as tasks, so compiler errors show up in the Problems panel. Run is also on the editor's Run button.
- **Ebe: Watch**: runs `ebe watch` as a background task: the program is built and restarted whenever a file changes, and the Problems panel shows the errors of the latest build. **Ebe: Watch with Hot Patches** runs `ebe watch --hot`, which patches the running program where it can.
- **Ebe: Test**: runs `ebe test`, asking for an optional name filter.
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

## Generic LSP clients (`ebe lsp`)

Any editor supporting the Language Server Protocol (Neovim, Helix, Emacs) can connect by launching `ebe lsp` over stdio in a directory containing `ebe.toml`:

- **Command:** `ebe lsp`
- **File extension:** `.ebe`
- **Root marker:** `ebe.toml`

`ebe lsp` is a lightweight stdio bridge that forwards requests to the workspace's long-lived daemon. If that daemon goes away (`ebe daemon stop`, say), the bridge starts a new one, tells it what the editor has open, and carries on. Unsaved editor buffers are analysed live in memory without writing temporary files or dirtying the cache.

### Supported LSP features

| Feature | Status | Notes |
|---|---|---|
| Diagnostics | Supported | Live syntax, resolution, type, exhaustiveness, and move-checking errors and warnings, with document versions for open buffers. Each has a code where tools may act on it (`unknown-name`, `not-mut`, ...; see [the codes](getting-started.md#diagnostics-for-tools)), its notes as related information, and what is unused or unreachable is marked unnecessary. |
| Quick fixes | Supported | Code actions for diagnostics: import a name or a trait (`use core::Cell;`), add `mut`, remove a `mut` that is not needed, name an unused variable `_x` (`Point { x: _x }` in a field pattern), remove an unused import, add the missing arms of a `match` as `todo()`, and fetch git dependencies that are not fetched yet (the `ebe.fetch` command). |
| Hover | Supported | Displays inferred types and item signatures. |
| Go-to-definition | Supported | Navigates across local packages, `[dependencies]`, and embedded `core/` sources. |
| Go-to-type-definition | Supported | Jumps from an inferred value, including a local binding, to its declared type. |
| Semantic tokens | Supported | Compiler-accurate token classification. |
| Document formatting | Supported | Powered by `ebe-fmt`. |
| Completion | Supported | Members after `.` (also in a buffer that does not parse yet), items after `::`, and the variables, items, imports and keywords in scope. Typing at least two characters of a name in a project source file can also suggest public items from available packages and insert their `use`. |
| Signature help | Supported | The function being called and the argument the cursor is at. |
| Inlay hints | Supported | The type of a variable whose type is not written (`let names: Vec<str>`), and the name of the parameter an argument is for when the argument does not say it: not for an argument named like its parameter (`width` or `size.width` for `width`), a parameter of one letter or starting with `_`, or the only argument of a method. |
| Document symbols | Supported | The outline of a file: functions, methods, constants, traits, structs with their fields, enums with their variants. |
| References | Supported | Every use of a function, type, constant, field, variant or variable across the project. |
| Workspace symbols | Supported | The project's functions, types, traits, constants, fields and variants, by the letters of their names in order (`sq` finds `Square`), with the package each is in. |
| Go to implementation | Supported | From a trait to its impls, from a method a trait declares to the methods of its impls, from a type to the impls of traits for it. |
| Document highlight | Supported | Every place in the file the symbol at the cursor is written, its declaration marked as a write. |
| Folding and selection ranges | Supported | Folding for blocks and lists over several lines, the `use` lines at the top and runs of comments; "expand selection" steps out through the syntax tree. |
| Rename | Supported | Clients with prepare-rename support can check whether the selected symbol can be renamed before prompting for a new name. Updates resolved project references and rejects name collisions, changes in binding, and new errors. References that are already unresolved may be missed. Names from `core` or a dependency cannot be renamed. |
| Organize imports | Supported | Sorts contiguous groups of `use` statements and preserves commented and attributed imports. |

## Formatting (`ebe fmt`)

`ebe fmt` formats `.ebe` files with a single deterministic style:

```bash
# Format every .ebe file under src/
ebe fmt

# Check formatting in CI (exits with status 1 if any file would change)
ebe fmt --check

# Format specific files
ebe fmt src/main.ebe src/store/store.ebe
```

`ebe fmt` normalises indentation and spacing, puts each statement on its own line, and opens multi-statement blocks while preserving your intentional line breaks elsewhere.
