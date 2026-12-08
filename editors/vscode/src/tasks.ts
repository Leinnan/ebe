// `ebe` tasks (check, build, run, watch, test, fmt) and the commands that run them.

import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";
import { requireEbe } from "./binary";
import { findRoot, workspaceRoots } from "./roots";

export const TASK_TYPE = "ebe";

export type EbeCommand = "check" | "build" | "run" | "watch" | "test" | "fmt" | "inspect";

export interface EbeTaskDefinition extends vscode.TaskDefinition {
  command: EbeCommand;
  args?: string[];
  release?: boolean;
  root?: string;
}

/** The argument list for `ebe <command>`, with the settings that apply to it. */
export function taskArgs(definition: EbeTaskDefinition): string[] {
  const args: string[] = [definition.command];
  if (definition.command === "build" || definition.command === "run" || definition.command === "watch") {
    if (definition.release) {
      args.push("--release");
    }
    const backend = vscode.workspace.getConfiguration("ebe").get<string>("build.backend", "");
    if (backend) {
      args.push("--backend", backend);
    }
  }
  return args.concat(definition.args ?? []);
}

function scopeFor(root: string): vscode.WorkspaceFolder | vscode.TaskScope {
  return vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root)) ?? vscode.TaskScope.Workspace;
}

function label(definition: EbeTaskDefinition, root: string): string {
  const parts: string[] = [definition.command];
  if (definition.release) {
    parts.push("--release");
  }
  parts.push(...(definition.args ?? []));
  const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root));
  const where = folder ? path.relative(folder.uri.fsPath, root) || folder.name : root;
  return `${parts.join(" ")} (${where})`;
}

/** Builds a task for `definition`, run in `root`; undefined when `ebe` cannot be found. */
export function makeTask(
  definition: EbeTaskDefinition,
  root: string,
  scope: vscode.WorkspaceFolder | vscode.TaskScope = scopeFor(root),
  name: string = label(definition, root),
): vscode.Task | undefined {
  const ebe = requireEbe();
  if (!ebe) {
    return undefined;
  }
  const execution = new vscode.ProcessExecution(ebe, taskArgs(definition), { cwd: root });
  // a watch runs until it is stopped, and its problems are those of its latest build
  const watching = definition.command === "watch";
  const task = new vscode.Task(definition, scope, name, "ebe", execution, [watching ? "$ebe-watch" : "$ebe"]);
  task.isBackground = watching;
  switch (definition.command) {
    case "build":
    case "check":
      task.group = vscode.TaskGroup.Build;
      break;
    case "test":
      task.group = vscode.TaskGroup.Test;
      break;
  }
  if (definition.command === "run" || watching || definition.command === "test") {
    task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, clear: true };
  } else {
    task.presentationOptions = { reveal: vscode.TaskRevealKind.Silent, clear: true };
  }
  return task;
}

export class EbeTaskProvider implements vscode.TaskProvider {
  async provideTasks(): Promise<vscode.Task[]> {
    const tasks: vscode.Task[] = [];
    for (const root of await workspaceRoots()) {
      for (const command of ["check", "build", "run", "test"] as const) {
        const task = makeTask({ type: TASK_TYPE, command, root }, root);
        if (task) {
          tasks.push(task);
        }
      }
    }
    return tasks;
  }

  resolveTask(task: vscode.Task): vscode.Task | undefined {
    const definition = task.definition as EbeTaskDefinition;
    if (!definition.command) {
      return undefined;
    }
    const folder = typeof task.scope === "object" ? task.scope : undefined;
    let root = definition.root;
    if (root && folder) {
      root = root.replace(/\$\{workspaceFolder\}/g, folder.uri.fsPath);
      if (!path.isAbsolute(root)) {
        root = path.join(folder.uri.fsPath, root);
      }
    }
    root ??= folder ? findRoot(folder.uri.fsPath) ?? folder.uri.fsPath : undefined;
    if (!root) {
      return undefined;
    }
    return makeTask(definition, root, task.scope ?? vscode.TaskScope.Workspace, task.name);
  }
}

/** The project to act on: the active Ebe file's, else the only one, else the user's pick. */
export async function pickRoot(): Promise<string | undefined> {
  const document = vscode.window.activeTextEditor?.document;
  if (document && document.uri.scheme === "file") {
    const root = findRoot(document.uri.fsPath);
    if (root) {
      return root;
    }
  }
  const roots = await workspaceRoots();
  if (roots.length === 0) {
    void vscode.window.showWarningMessage("Ebe: no ebe.toml found in this workspace.");
    return undefined;
  }
  if (roots.length === 1) {
    return roots[0];
  }
  const items = roots.map((root) => {
    const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root));
    return {
      label: path.basename(root),
      description: folder ? path.relative(folder.uri.fsPath, root) : root,
      root,
    };
  });
  const choice = await vscode.window.showQuickPick(items, { placeHolder: "Select an Ebe project" });
  return choice?.root;
}

/**
 * The programs of a project, read from the `[bin.<name>]` tables of its ebe.toml, with the
 * root package's (named after the package) first. Empty when it declares none.
 */
export function programs(root: string): string[] {
  let text: string;
  try {
    text = fs.readFileSync(path.join(root, "ebe.toml"), "utf8");
  } catch {
    return [];
  }
  const bins = [...text.matchAll(/^\s*\[bin\.("?)([^"\]]+)\1\]/gm)].map((m) => m[2].trim());
  if (bins.length === 0) {
    return [];
  }
  const name = /^\s*name\s*=\s*"([^"]+)"/m.exec(text)?.[1];
  return [...new Set(name ? [name, ...bins] : bins)];
}

/** Asks which program to run when the project has more than one; `[]` when it has one. */
export async function pickProgram(root: string): Promise<string[] | undefined> {
  const names = programs(root);
  if (names.length === 0) {
    return [];
  }
  const choice = await vscode.window.showQuickPick(names, { placeHolder: "Select the program to run" });
  return choice === undefined ? undefined : ["--bin", choice];
}

/** Runs `ebe <command>` for a project, as a task so the problem matcher applies. */
export async function runCommand(
  command: EbeCommand,
  options: { root?: string; args?: string[] } = {},
): Promise<void> {
  const root = options.root ?? (await pickRoot());
  if (!root) {
    return;
  }
  // save edits first, as `cargo run` users expect: the CLI builds what is on disk
  await vscode.workspace.saveAll(false);
  const task = makeTask({ type: TASK_TYPE, command, args: options.args, root }, root);
  if (task) {
    await vscode.tasks.executeTask(task);
  }
}
