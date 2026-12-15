// VS Code extension for Ebe. Like the Zed extension it starts `ebe lsp`, a thin bridge to the
// per-workspace Ebe daemon, which does all the real work; on top of that it offers the CLI's
// commands as tasks.

import * as vscode from "vscode";
import { State } from "vscode-languageclient/node";
import { ClientManager, LspPin } from "./clients";
import { MANIFEST, clearRootCache, findRoot } from "./roots";
import { EbeTaskProvider, TASK_TYPE, pickProgram, pickRoot, runCommand } from "./tasks";
import { debugTest } from "./debugTest";
import { TypeLayout, layoutHtml } from "./layoutView";
import { FETCH_COMMAND, SERVER_FETCH, fetchRoot } from "./serverCommands";

let manager: ClientManager | undefined;

/** The API returned from `activate`, used by the extension's tests. */
export interface EbeApi {
  clients: ClientManager;
}

export async function activate(context: vscode.ExtensionContext): Promise<EbeApi> {
  const output = vscode.window.createOutputChannel("Ebe", { log: true });
  const clients = new ClientManager(output);
  manager = clients;
  context.subscriptions.push(output);

  const status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 0);
  status.command = "ebe.showOutput";
  context.subscriptions.push(status);
  const updateStatus = () => {
    const document = vscode.window.activeTextEditor?.document;
    if (!document || document.languageId !== "ebe") {
      status.hide();
      return;
    }
    const root = document.uri.scheme === "file" ? findRoot(document.uri.fsPath) : undefined;
    const client = root ? clients.get(root) : undefined;
    const configuration = root ? clients.configuration(root) : undefined;
    status.command = "ebe.showOutput";
    if (!root) {
      status.text = "$(warning) Ebe";
      status.tooltip = `No ${MANIFEST} above this file`;
    } else if (!client || client.state === State.Stopped) {
      status.text = "$(error) Ebe";
      status.tooltip = `The language server for ${root} is not running. Click for the output.`;
    } else if (client.state === State.Starting) {
      status.text = "$(sync~spin) Ebe";
      status.tooltip = `Starting the language server for ${root}`;
    } else if (configuration) {
      status.text = `$(check) Ebe: ${configuration.label}`;
      const mode = configuration.mode === "pinned" ? "Pinned" : "Following recent builds";
      status.tooltip = `${mode} for ${root}. Click to select an LSP configuration.`;
      status.command = "ebe.selectLspConfiguration";
    } else {
      status.text = "$(check) Ebe";
      status.tooltip = `Language server running for ${root}`;
    }
    status.show();
  };
  context.subscriptions.push(
    clients.onDidChangeState(updateStatus),
    vscode.window.onDidChangeActiveTextEditor(updateStatus),
  );

  // Servers start with the first file of each project.
  context.subscriptions.push(
    vscode.workspace.onDidOpenTextDocument((document) => void clients.ensureFor(document)),
    vscode.workspace.onDidChangeWorkspaceFolders((event) => {
      for (const folder of event.removed) {
        void clients.stopUnder(folder);
      }
    }),
  );

  const manifests = vscode.workspace.createFileSystemWatcher(`**/${MANIFEST}`, false, true, false);
  const onManifest = () => {
    clearRootCache();
    for (const document of vscode.workspace.textDocuments) {
      void clients.ensureFor(document);
    }
  };
  context.subscriptions.push(manifests, manifests.onDidCreate(onManifest), manifests.onDidDelete(onManifest));

  context.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration(async (event) => {
      if (event.affectsConfiguration("ebe.lsp.configuration")) {
        await clients.refreshConfiguration();
      }
      if (event.affectsConfiguration("ebe.path") || event.affectsConfiguration("ebe.trace.server")) {
        const choice = await vscode.window.showInformationMessage(
          "Ebe: restart the language servers to apply the new settings?",
          "Restart",
        );
        if (choice === "Restart") {
          await clients.restart();
        }
      }
    }),
  );

  context.subscriptions.push(
    vscode.tasks.registerTaskProvider(TASK_TYPE, new EbeTaskProvider()),
  );

  context.subscriptions.push(
    vscode.commands.registerCommand("ebe.showOutput", () => output.show()),
    vscode.commands.registerCommand("ebe.selectLspConfiguration", async () => {
      const root = await pickRoot();
      if (!root) {
        return;
      }
      const mode = await vscode.window.showQuickPick(["Follow recent builds", "Pin a configuration"]);
      if (mode === "Follow recent builds") {
        await clients.setConfiguration(root, null);
        return;
      }
      if (mode !== "Pin a configuration") {
        return;
      }
      const active = clients.configuration(root)?.configuration;
      const target = await vscode.window.showInputBox({
        prompt: "Target (host, wasm, ios, ios-sim, android, or a supported target triple)",
        value: active?.target ?? "host",
      });
      if (target === undefined) {
        return;
      }
      const features = await vscode.window.showInputBox({
        prompt: "Additional features, separated by commas or spaces",
        value: active?.features?.join(",") ?? "",
      });
      if (features === undefined) {
        return;
      }
      const defaults = await vscode.window.showQuickPick(["Use default features", "Disable default features"]);
      if (defaults === undefined) {
        return;
      }
      const pin: LspPin = {
        target: target.trim() || "host",
        features: features.split(/[ ,]+/).filter(Boolean),
        noDefaultFeatures: defaults === "Disable default features",
      };
      await clients.setConfiguration(root, pin);
    }),
    vscode.commands.registerCommand("ebe.restartServer", async () => {
      const document = vscode.window.activeTextEditor?.document;
      const root = document?.uri.scheme === "file" ? findRoot(document.uri.fsPath) : undefined;
      if (root) {
        await clients.restart([root]);
        return;
      }
      const roots = clients.roots();
      if (roots.length <= 1) {
        await clients.restart();
        return;
      }
      const all = "All projects";
      const choice = await vscode.window.showQuickPick([all, ...roots], {
        placeHolder: "Restart the language server of",
      });
      if (choice) {
        await clients.restart(choice === all ? undefined : [choice]);
      }
    }),
    vscode.commands.registerCommand("ebe.run", async () => {
      const root = await pickRoot();
      if (!root) {
        return;
      }
      const args = await pickProgram(root);
      if (args !== undefined) {
        await runCommand("run", { root, args });
      }
    }),
    vscode.commands.registerCommand("ebe.watch", async () => {
      const root = await pickRoot();
      if (!root) {
        return;
      }
      const args = await pickProgram(root);
      if (args !== undefined) {
        await runCommand("watch", { root, args });
      }
    }),
    vscode.commands.registerCommand("ebe.watchHot", async () => {
      const root = await pickRoot();
      if (!root) {
        return;
      }
      const args = await pickProgram(root);
      if (args !== undefined) {
        await runCommand("watch", { root, args: ["--hot", ...args] });
      }
    }),
    vscode.commands.registerCommand("ebe.build", () => runCommand("build")),
    vscode.commands.registerCommand("ebe.check", () => runCommand("check")),
    vscode.commands.registerCommand("ebe.test", async () => {
      const root = await pickRoot();
      if (!root) {
        return;
      }
      const filter = await vscode.window.showInputBox({
        prompt: "Run the tests whose name contains (leave empty for all)",
        placeHolder: "filter",
      });
      if (filter === undefined) {
        return;
      }
      await runCommand("test", { root, args: filter.trim() ? [filter.trim()] : [] });
    }),
    vscode.commands.registerCommand("ebe.runTest", (root: string, name: string) =>
      runCommand("test", { root, args: ["--exact", name] }),
    ),
    vscode.commands.registerCommand("ebe.debugTest", (root: string, name: string) => debugTest(root, name)),
    vscode.commands.registerCommand("ebe.runExample", (root: string, name: string) =>
      runCommand("run", { root, args: ["--example", name] }),
    ),
    vscode.commands.registerCommand("ebe.runDocTest", (root: string, name: string) =>
      runCommand("test", { root, args: ["--doc", "--exact", name] }),
    ),
    // the quick fix of a dependency that is not fetched yet, and the same from the palette:
    // the server of the project runs `ebe fetch` and reads the manifests again
    vscode.commands.registerCommand(FETCH_COMMAND, async (requested?: unknown) => {
      const document = vscode.window.activeTextEditor?.document;
      const active = document?.uri.scheme === "file" ? findRoot(document.uri.fsPath) : undefined;
      const root = fetchRoot(requested, active, clients.roots());
      const client = root ? clients.get(root) : undefined;
      if (!root || !client) {
        void vscode.window.showWarningMessage(
          "Ebe: no language server is running for the project whose dependencies are to be fetched. Open one of its files first.",
        );
        return;
      }
      try {
        await client.sendRequest("workspace/executeCommand", { command: SERVER_FETCH, arguments: [] });
      } catch (error) {
        output.error(`fetching the dependencies of ${root} failed: ${String(error)}`);
        void vscode.window.showErrorMessage(`Ebe: fetching the dependencies failed: ${String(error)}`);
      }
    }),
    vscode.commands.registerCommand("ebe.inspect", async () => {
      const root = await pickRoot();
      if (!root) {
        return;
      }
      await runCommand("inspect", { root, args: ["--serve", "--open"] });
    }),
  );

  // Flowistry-style focus slicing backed by the `ebe/slice` LSP request.
  const dimDecoration = vscode.window.createTextEditorDecorationType({ opacity: "0.35" });
  const moveDecoration = vscode.window.createTextEditorDecorationType({
    backgroundColor: "rgba(210, 153, 34, 0.22)",
    border: "1px solid rgba(210, 153, 34, 0.6)",
  });
  const dropDecoration = vscode.window.createTextEditorDecorationType({
    backgroundColor: "rgba(248, 81, 73, 0.22)",
    border: "1px solid rgba(248, 81, 73, 0.6)",
  });
  const clearSlice = (editor?: vscode.TextEditor) => {
    const targets = editor ? [editor] : vscode.window.visibleTextEditors;
    for (const ed of targets) {
      ed.setDecorations(dimDecoration, []);
      ed.setDecorations(moveDecoration, []);
      ed.setDecorations(dropDecoration, []);
    }
  };
  interface SliceRange {
    start: { line: number; character: number };
    end: { line: number; character: number };
  }
  interface EbeSliceReply {
    targetName: string;
    direction: string;
    functionRange: SliceRange;
    focusRanges: SliceRange[];
    moveRanges: SliceRange[];
    dropRanges: SliceRange[];
  }
  const toRange = (r: SliceRange) =>
    new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);

  let sliceRequest = 0;
  context.subscriptions.push(
    vscode.workspace.onDidChangeTextDocument(({ document }) => {
      for (const editor of vscode.window.visibleTextEditors) {
        if (editor.document === document) clearSlice(editor);
      }
    }),
    dimDecoration,
    moveDecoration,
    dropDecoration,
    vscode.commands.registerCommand("ebe.clearSlice", () => { sliceRequest++; clearSlice(); }),
    vscode.commands.registerCommand("ebe.focusSlice", async () => {
      const editor = vscode.window.activeTextEditor;
      if (!editor || editor.document.languageId !== "ebe") {
        return;
      }
      const root = findRoot(editor.document.uri.fsPath);
      const client = root ? clients.get(root) : undefined;
      if (!client) {
        void vscode.window.showWarningMessage("Ebe language server is not running for this file.");
        return;
      }
      const requested = ++sliceRequest;
      const version = editor.document.version;
      const position = editor.selection.active;
      let reply: EbeSliceReply | null;
      try {
        reply = await client.sendRequest<EbeSliceReply | null>("ebe/slice", {
          textDocument: { uri: editor.document.uri.toString() },
          position: { line: position.line, character: position.character },
          direction: "both",
        });
      } catch {
        if (requested === sliceRequest) {
          clearSlice(editor);
          void vscode.window.showWarningMessage("Ebe could not load a dataflow slice for this file.");
        }
        return;
      }
      if (requested !== sliceRequest || editor.document.version !== version
          || vscode.window.activeTextEditor !== editor || !editor.selection.active.isEqual(position)) {
        return;
      }
      if (!reply) {
        clearSlice(editor);
        void vscode.window.showInformationMessage("No dataflow slice found at cursor.");
        return;
      }
      const focusLines = new Set<number>();
      for (const r of reply.focusRanges) {
        for (let l = r.start.line; l <= r.end.line; l++) {
          focusLines.add(l);
        }
      }
      const dimRanges: vscode.Range[] = [];
      for (let l = reply.functionRange.start.line; l <= reply.functionRange.end.line; l++) {
        if (!focusLines.has(l) && l < editor.document.lineCount) {
          dimRanges.push(editor.document.lineAt(l).range);
        }
      }
      editor.setDecorations(dimDecoration, dimRanges);
      editor.setDecorations(moveDecoration, reply.moveRanges.map(toRange));
      editor.setDecorations(dropDecoration, reply.dropRanges.map(toRange));
      vscode.window.setStatusBarMessage(`Ebe slice: ${reply.targetName} (${reply.direction})`, 4000);
    }),
  );

  // The memory layout of the type at the cursor, drawn from the `ebe/typeLayout` request.
  let layoutPanel: vscode.WebviewPanel | undefined;
  context.subscriptions.push(
    vscode.commands.registerCommand("ebe.showLayout", async () => {
      const editor = vscode.window.activeTextEditor;
      if (!editor || editor.document.languageId !== "ebe") {
        return;
      }
      const root = findRoot(editor.document.uri.fsPath);
      const client = root ? clients.get(root) : undefined;
      if (!client) {
        void vscode.window.showWarningMessage("Ebe language server is not running for this file.");
        return;
      }
      const position = editor.selection.active;
      let layout: TypeLayout | null;
      try {
        layout = await client.sendRequest<TypeLayout | null>("ebe/typeLayout", {
          textDocument: { uri: editor.document.uri.toString() },
          position: { line: position.line, character: position.character },
        });
      } catch {
        void vscode.window.showWarningMessage("Ebe could not work out a memory layout for this file.");
        return;
      }
      if (!layout) {
        void vscode.window.showInformationMessage("Nothing with a memory layout at the cursor: put it on a type, a variable or a field.");
        return;
      }
      if (!layoutPanel) {
        layoutPanel = vscode.window.createWebviewPanel(
          "ebe.layout",
          "Ebe layout",
          { viewColumn: vscode.ViewColumn.Beside, preserveFocus: true },
          { enableScripts: false },
        );
        layoutPanel.onDidDispose(() => { layoutPanel = undefined; });
      }
      layoutPanel.title = `Layout: ${layout.name}`;
      layoutPanel.webview.html = layoutHtml(layout);
      layoutPanel.reveal(undefined, true);
    }),
    { dispose: () => layoutPanel?.dispose() },
  );

  for (const document of vscode.workspace.textDocuments) {
    void clients.ensureFor(document);
  }
  updateStatus();
  return { clients };
}

export async function deactivate(): Promise<void> {
  await manager?.dispose();
  manager = undefined;
}
