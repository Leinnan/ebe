// What the extension tells each language server it starts, and the commands it runs for them.
//
// A workspace has one server per project. A command a server announces in its capabilities
// (`executeCommandProvider`) is registered with VS Code by the language client under the
// command's own name, and VS Code has one registry: the second server that announced the same
// command failed to start. So the extension registers the commands itself, once, and says so
// to every server (`initializationOptions`); a server that is told announces none, and names
// the extension's commands in what it sends, with the project they are for.

/** The commands of the code lenses, which the server puts above tests and examples. */
export const LENS_COMMANDS = ["ebe.runTest", "ebe.debugTest", "ebe.runExample", "ebe.runDocTest"];

/** The command of the "Fetch the git dependencies" quick fix; its argument is the project. */
export const FETCH_COMMAND = "ebe.fetchDependencies";

/** What the server carries the fetch out on, as a `workspace/executeCommand` request. */
export const SERVER_FETCH = "ebe.fetch";

/** The `initializationOptions` of every server the extension starts. */
export function initializationOptions(): { clientCommands: string[]; codicons: boolean } {
  return { clientCommands: [...LENS_COMMANDS, FETCH_COMMAND], codicons: true };
}

/**
 * The project a fetch is for: the one the command was given (the quick fix gives it), else
 * that of the file in front, else the only project that has a server.
 */
export function fetchRoot(requested: unknown, active: string | undefined, running: string[]): string | undefined {
  if (typeof requested === "string" && requested !== "") {
    return requested;
  }
  if (active !== undefined) {
    return active;
  }
  return running.length === 1 ? running[0] : undefined;
}

/**
 * The commands the language client registers with VS Code for a server, from the server's
 * answer to `initialize`: those it announces statically.
 */
export function announcedCommands(capabilities: { executeCommandProvider?: { commands?: string[] } } | undefined): string[] {
  return capabilities?.executeCommandProvider?.commands ?? [];
}
