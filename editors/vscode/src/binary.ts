// Finds the `ebe` executable: the `ebe.path` setting, or else `ebe` on PATH.

import * as fs from "fs";
import * as os from "os";
import * as path from "path";
import * as vscode from "vscode";

export const INSTALL_HINT =
  "the `ebe` executable was not found on PATH; install it with `curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh` (`irm https://ebe.mevlyshkin.com/install.ps1 | iex` on Windows), build it with `cargo install --path crates/ebe`, or set `ebe.path`";

function isFile(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile();
  } catch {
    return false;
  }
}

function expand(setting: string): string {
  let value = setting.trim();
  if (value === "~" || value.startsWith("~/") || value.startsWith("~\\")) {
    value = path.join(os.homedir(), value.slice(1));
  }
  const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  if (folder) {
    value = value.replace(/\$\{workspaceFolder\}/g, folder);
  }
  return value;
}

/** Looks `name` up on PATH, honouring PATHEXT on Windows. */
export function which(name: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  const pathVar = env.PATH ?? env.Path ?? "";
  const extensions =
    process.platform === "win32"
      ? ["", ...(env.PATHEXT ?? ".EXE;.CMD;.BAT;.COM").split(";").filter(Boolean)]
      : [""];
  for (const dir of pathVar.split(path.delimiter)) {
    if (!dir) {
      continue;
    }
    for (const ext of extensions) {
      const candidate = path.join(dir, name + ext);
      if (isFile(candidate)) {
        return candidate;
      }
    }
  }
  return undefined;
}

/** The executable to run, or undefined when none can be found. */
export function resolveEbe(): string | undefined {
  const configured = vscode.workspace.getConfiguration("ebe").get<string>("path", "");
  if (configured.trim() !== "") {
    const expanded = expand(configured);
    if (path.isAbsolute(expanded) || expanded.includes("/") || expanded.includes("\\")) {
      const absolute = path.resolve(expanded);
      if (isFile(absolute)) {
        return absolute;
      }
      if (process.platform === "win32" && isFile(absolute + ".exe")) {
        return absolute + ".exe";
      }
      return undefined;
    }
    return which(expanded);
  }
  return which("ebe");
}

let warned = false;

/** Resolves the executable, telling the user once (per session) when it is missing. */
export function requireEbe(): string | undefined {
  const found = resolveEbe();
  if (!found && !warned) {
    warned = true;
    const configured = vscode.workspace.getConfiguration("ebe").get<string>("path", "");
    const message = configured
      ? `Ebe: \`ebe.path\` is set to "${configured}", but no executable is there.`
      : `Ebe: ${INSTALL_HINT}.`;
    void vscode.window.showErrorMessage(message, "Open Settings").then((choice) => {
      if (choice === "Open Settings") {
        void vscode.commands.executeCommand("workbench.action.openSettings", "ebe.path");
      }
    });
  }
  if (found) {
    warned = false;
  }
  return found;
}
