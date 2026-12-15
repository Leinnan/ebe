# Ebe for Visual Studio Code

Language support for [Ebe](https://github.com/Leinnan/ebe). Like the Zed extension in
`editors/zed`, it starts `ebe lsp`, a thin bridge to the selected workspace daemon, which does all
the real work:

- live diagnostics (syntax, resolution, types, exhaustiveness, moves) for unsaved buffers
- hover, with the size of types and the offset of fields; go to definition (into
  dependencies and `core`), references, rename
- quick fixes, and reordering the fields of a struct to take fewer bytes
- completion and signature help
- document outline
- compiler-accurate semantic highlighting, with a TextMate grammar as the fallback
- formatting with `ebe fmt`

It also adds the CLI's commands: **Ebe: Run**, **Build**, **Check** and **Test** (also offered
as `ebe` tasks, with a problem matcher for the compiler's errors), **Run test** and **Debug**
lenses above each `#[test]` function (debugging with the CodeLLDB extension), **Run doc
test** at each example of a doc comment, **Run example** above an example's `fn main`, **Ebe:
Fetch Git Dependencies** (also the quick fix on a dependency in `ebe.toml` that is not fetched
yet), and **Ebe: Restart Language Server**.

**Ebe: Show Memory Layout** (also in the editor's context menu) opens a view of the type at
the cursor: its fields drawn to scale, the padding between them, where cache lines start, and
the field order that would take the fewest bytes.

## Requirements

The extension requires VS Code 1.101 or later.

`ebe` must be on your `PATH` (`cargo install --path crates/ebe` from a checkout), or named
by the `ebe.path` setting.

## Install

To build from a checkout, use Node.js 22.12 or later:

```sh
cd editors/vscode
npm ci
npm run package
code --install-extension ebe-0.1.0.vsix
```

To work on the extension, open `editors/vscode` in VS Code and press F5. That opens
`examples/inventory` in a window with the extension loaded.

## Projects

`ebe lsp` serves the project around its working directory, so the extension starts one server
per `ebe.toml`. The server starts when you open the first file of that project. A file is served
by its nearest `ebe.toml`, as the `ebe` CLI would choose, so a folder holding many projects (like
this repository's `examples/`) works. A file with no `ebe.toml` above it gets highlighting only.
The commands the servers' code lenses and quick fixes name are registered by the extension,
once for all of them: each server is told so when it starts (`src/serverCommands.ts`).

The Ebe status item shows the active target and features. By default the editor follows the
workspace’s most recent `ebe run`, `ebe build`, or `ebe bundle`. Click the status item or run
**Ebe: Select LSP Configuration** to pin a configuration or resume following builds.
The command saves the pin for the VS Code workspace folder. For a loose file outside a
workspace folder, the choice lasts for the current editor session.

## Settings

| Setting | Default | |
|---|---|---|
| `ebe.path` | `""` | The `ebe` executable. Empty means look it up on `PATH`. |
| `ebe.trace.server` | `off` | Log LSP traffic to the "Ebe Trace" output channel. |
| `ebe.lsp.configuration` | `null` | Follow recent builds, or pin an object such as `{"target":"ios-sim","features":["editor"],"noDefaultFeatures":true}`. |
| `ebe.build.backend` | `""` | `--backend` for Build and Run: `cranelift` or `llvm`. |
| `ebe.testCodeLens` | `true` | Show **Run test** and **Debug** (with CodeLLDB) above `#[test]` functions, **Run doc test** at doc examples and **Run example** above an example's `fn main`. |

To format on save:

```json
{
  "[ebe]": { "editor.formatOnSave": true }
}
```

## Tasks

```json
{
  "version": "2.0.0",
  "tasks": [
    { "type": "ebe", "command": "run", "release": true, "args": ["--", "--verbose"], "problemMatcher": ["$ebe"] }
  ]
}
```

`command` is one of `check`, `build`, `run`, `test` or `fmt`. `root` names the project directory
when it is not the workspace folder.

## Development

| Script | |
|---|---|
| `npm run check` | Type-check. |
| `npm run test:unit` | Check that the grammar knows every compiler keyword and primitive, and verify the TextMate scopes marked in `test/grammar/sample.ebe`. |
| `npm test` | Run the end-to-end test against `examples/inventory`. Needs `ebe` on `PATH`, or `EBE_PATH`. Downloads stable VS Code by default. Set `VSCODE_VERSION` to download a specific version or `VSCODE_EXECUTABLE` to use an installed copy. |
| `npm run package` | Build `ebe-<version>.vsix`. |
