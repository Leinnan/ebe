// VS Code extension for Ebe. Like the Zed extension it starts `ebe lsp`, a thin bridge to the
// per-workspace Ebe daemon, which does all the real work; on top of that it offers the CLI's
// commands as tasks.

import * as vscode from "vscode";
import { State } from "vscode-languageclient/node";
import { ClientManager } from "./clients";
import { MANIFEST, clearRootCache, findRoot } from "./roots";
import { EbeTaskProvider, TASK_TYPE, pickProgram, pickRoot, runCommand } from "./tasks";
import { debugTest } from "./debugTest";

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
    if (!root) {
      status.text = "$(warning) Ebe";
      status.tooltip = `No ${MANIFEST} above this file`;
    } else if (!client || client.state === State.Stopped) {
      status.text = "$(error) Ebe";
      status.tooltip = `The language server for ${root} is not running. Click for the output.`;
    } else if (client.state === State.Starting) {
      status.text = "$(sync~spin) Ebe";
      status.tooltip = `Starting the language server for ${root}`;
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
