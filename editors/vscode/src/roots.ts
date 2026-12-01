// Project discovery. `ebe lsp` and the other commands find their project by walking up from
// the working directory to the nearest `ebe.toml` (ebe_engine::find_root); this mirrors it so
// each file is served by the project the CLI would pick.

import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";

export const MANIFEST = "ebe.toml";

const cache = new Map<string, string | null>();

function key(dir: string): string {
  return process.platform === "win32" ? dir.toLowerCase() : dir;
}

/** The directory of the nearest `ebe.toml` at or above `fsPath`, or undefined. */
export function findRoot(fsPath: string): string | undefined {
  let dir = path.resolve(fsPath);
  try {
    if (!fs.statSync(dir).isDirectory()) {
      dir = path.dirname(dir);
    }
  } catch {
    dir = path.dirname(dir);
  }
  const visited: string[] = [];
  let found: string | null = null;
  for (;;) {
    const cached = cache.get(key(dir));
    if (cached !== undefined) {
      found = cached;
      break;
    }
    visited.push(dir);
    if (isFile(path.join(dir, MANIFEST))) {
      found = dir;
      break;
    }
    const parent = path.dirname(dir);
    if (parent === dir) {
      break;
    }
    dir = parent;
  }
  for (const v of visited) {
    cache.set(key(v), found);
  }
  return found ?? undefined;
}

export function sameRoot(a: string, b: string): boolean {
  return key(path.resolve(a)) === key(path.resolve(b));
}

/** The project root of an open document, when it is an Ebe file on disk. */
export function rootOf(document: vscode.TextDocument): string | undefined {
  if (document.languageId !== "ebe" || document.uri.scheme !== "file") {
    return undefined;
  }
  return findRoot(document.uri.fsPath);
}

/** Every project root in the open workspace folders. */
export async function workspaceRoots(): Promise<string[]> {
  const manifests = await vscode.workspace.findFiles(
    `**/${MANIFEST}`,
    "**/{node_modules,target,.ebe,.git}/**",
  );
  const roots = manifests.map((uri) => path.dirname(uri.fsPath));
  roots.sort((a, b) => a.localeCompare(b));
  return roots;
}

/** Forgets cached lookups; called when a manifest appears or disappears. */
export function clearRootCache(): void {
  cache.clear();
}

function isFile(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile();
  } catch {
    return false;
  }
}
