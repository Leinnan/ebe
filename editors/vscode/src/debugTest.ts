// "Debug" above a test: build it with `ebe test --no-run`, which prints how to run that one
// test, and start that under CodeLLDB.

import { execFile } from "child_process";
import * as vscode from "vscode";
import { requireEbe } from "./binary";

const CODELLDB = "vadimcn.vscode-lldb";

/** How `ebe test --no-run --format json` says to run one test. */
interface TestCommand {
  type: string;
  name: string;
  program: string;
  args: string[];
  cwd: string;
  env: Record<string, string>;
}

function run(program: string, args: string[], cwd: string): Promise<{ ok: boolean; stdout: string; stderr: string }> {
  return new Promise((resolve) => {
    execFile(program, args, { cwd, maxBuffer: 16 * 1024 * 1024 }, (error, stdout, stderr) => {
      resolve({ ok: !error, stdout, stderr });
    });
  });
}

export async function debugTest(root: string, name: string): Promise<void> {
  if (!vscode.extensions.getExtension(CODELLDB)) {
    const choice = await vscode.window.showWarningMessage(
      "Debugging a test needs the CodeLLDB extension.",
      "Install CodeLLDB",
    );
    if (choice) {
      await vscode.commands.executeCommand("workbench.extensions.installExtension", CODELLDB);
    }
    return;
  }
  const ebe = requireEbe();
  if (!ebe) {
    return;
  }
  await vscode.workspace.saveAll(false);
  const built = await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Notification, title: `Building ${name}` },
    () => run(ebe, ["test", "--exact", name, "--no-run", "--format", "json"], root),
  );
  const line = built.stdout.split("\n").find((l) => l.startsWith("{"));
  if (!built.ok || !line) {
    void vscode.window.showErrorMessage(`Ebe: cannot build the test ${name}: ${built.stderr.trim() || built.stdout.trim()}`);
    return;
  }
  const test = JSON.parse(line) as TestCommand;
  const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root));
  await vscode.debug.startDebugging(folder, {
    type: "lldb",
    request: "launch",
    name: `Debug ${test.name}`,
    program: test.program,
    args: test.args,
    cwd: test.cwd,
    env: test.env,
  });
}
