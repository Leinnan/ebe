// End-to-end check: open examples/inventory and talk to the real `ebe lsp` (which must be on
// PATH, or named by EBE_PATH).

import * as assert from "assert";
import * as path from "path";
import * as vscode from "vscode";
import { State } from "vscode-languageclient/node";
import type { EbeApi } from "../../src/extension";

const inventory = path.resolve(__dirname, "..", "..", "..", "..", "..", "examples", "inventory");

async function waitFor<T>(what: string, probe: () => Promise<T | undefined> | T | undefined, ms = 60_000): Promise<T> {
  const deadline = Date.now() + ms;
  for (;;) {
    const value = await probe();
    if (value !== undefined && value !== null) {
      return value;
    }
    if (Date.now() > deadline) {
      throw new Error(`timed out waiting for ${what}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

suite("Ebe extension", function () {
  this.timeout(120_000);
  let document: vscode.TextDocument;

  suiteSetup(async () => {
    if (process.env.EBE_PATH) {
      await vscode.workspace.getConfiguration("ebe").update("path", process.env.EBE_PATH, vscode.ConfigurationTarget.Global);
    }
    const extension = vscode.extensions.getExtension<EbeApi>("ebe-lang.ebe");
    assert.ok(extension, "extension not found");
    const api = await extension.activate();
    document = await vscode.workspace.openTextDocument(path.join(inventory, "src", "main.ebe"));
    await vscode.window.showTextDocument(document);
    assert.strictEqual(document.languageId, "ebe");
    await waitFor("the language server", () => {
      const client = api.clients.get(inventory);
      return client?.state === State.Running ? client : undefined;
    });
  });

  test("one server per project, started in the project", async () => {
    const extension = vscode.extensions.getExtension<EbeApi>("ebe-lang.ebe")!;
    const roots = extension.exports.clients.roots().map((r) => r.toLowerCase());
    assert.deepStrictEqual(roots, [inventory.toLowerCase()]);
  });

  test("the running client reports its LSP configuration", async () => {
    const extension = vscode.extensions.getExtension<EbeApi>("ebe-lang.ebe")!;
    const active = await waitFor("the LSP configuration", () => extension.exports.clients.configuration(inventory));
    assert.strictEqual(active.mode, "follow");
    assert.ok(active.configuration.target);
    assert.ok(active.label);
  });

  test("hover shows a type", async () => {
    const offset = document.getText().indexOf("checkout(store") + 2;
    const hovers = await waitFor("hover", async () => {
      const result = await vscode.commands.executeCommand<vscode.Hover[]>(
        "vscode.executeHoverProvider",
        document.uri,
        document.positionAt(offset),
      );
      return result && result.length > 0 ? result : undefined;
    });
    const text = hovers
      .flatMap((h) => h.contents)
      .map((c) => (typeof c === "string" ? c : c.value))
      .join("\n");
    assert.match(text, /checkout/);
  });

  test("semantic tokens come from the server", async () => {
    const tokens = await waitFor("semantic tokens", async () => {
      const result = await vscode.commands.executeCommand<vscode.SemanticTokens>(
        "vscode.provideDocumentSemanticTokens",
        document.uri,
      );
      return result && result.data.length > 0 ? result : undefined;
    });
    assert.ok(tokens.data.length % 5 === 0);
  });

  test("go to definition crosses packages", async () => {
    const offset = document.getText().indexOf("Store::new") + 1;
    const locations = await waitFor("definition", async () => {
      const result = await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>(
        "vscode.executeDefinitionProvider",
        document.uri,
        document.positionAt(offset),
      );
      return result && result.length > 0 ? result : undefined;
    });
    const target = "targetUri" in locations[0] ? locations[0].targetUri : locations[0].uri;
    assert.match(target.fsPath, /store/);
  });

  test("formatting runs", async () => {
    const edits = await vscode.commands.executeCommand<vscode.TextEdit[]>(
      "vscode.executeFormatDocumentProvider",
      document.uri,
      { insertSpaces: true, tabSize: 4 },
    );
    // the example is already formatted, so there may be nothing to change
    assert.ok(Array.isArray(edits) || edits === undefined);
  });

  test("tasks are provided for the project", async () => {
    const tasks = await vscode.tasks.fetchTasks({ type: "ebe" });
    const names = tasks.map((t) => t.name);
    for (const command of ["check", "build", "run", "test"]) {
      assert.ok(names.some((n) => n.startsWith(`${command} `)), `no ${command} task in ${names.join(", ")}`);
    }
  });

  test("the check task runs ebe in the project", async () => {
    const tasks = await vscode.tasks.fetchTasks({ type: "ebe" });
    const check = tasks.find((t) => t.name.startsWith("check "));
    assert.ok(check);
    const ended = new Promise<number | undefined>((resolve) => {
      const listener = vscode.tasks.onDidEndTaskProcess((event) => {
        if (event.execution.task.name === check.name) {
          listener.dispose();
          resolve(event.exitCode);
        }
      });
    });
    await vscode.tasks.executeTask(check);
    assert.strictEqual(await ended, 0);
  });
});
