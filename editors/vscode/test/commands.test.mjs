// One server per project, one registry of commands in VS Code: a command that every server
// announced was registered again by the second server, which then failed to start. The
// extension registers the commands itself and tells the servers so; this keeps the two
// sides, and the names they use, in step.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  FETCH_COMMAND,
  LENS_COMMANDS,
  SERVER_FETCH,
  announcedCommands,
  fetchRoot,
  initializationOptions,
} from "../src/serverCommands.ts";

const here = dirname(fileURLToPath(import.meta.url));
const extension = join(here, "..");
const repo = join(extension, "..", "..");
const read = (path) => readFileSync(path, "utf8");
const manifest = JSON.parse(read(join(extension, "package.json")));
const extensionTs = read(join(extension, "src", "extension.ts"));
const clientsTs = read(join(extension, "src", "clients.ts"));
const lspRs = read(join(repo, "crates", "ebe-daemon", "src", "lsp.rs"));

/** The value of a `const NAME: &str = "..";` of the server. */
function serverConst(name) {
  const found = new RegExp(`const ${name}: &str = "([^"]+)";`).exec(lspRs);
  assert.ok(found, `no const ${name} in lsp.rs`);
  return found[1];
}

/** VS Code's registry of commands: a name can be registered once. */
class Registry {
  names = new Set();
  register(name) {
    if (this.names.has(name)) {
      throw new Error(`command '${name}' already exists`);
    }
    this.names.add(name);
  }
}

/** What starting a language client does with the server's answer to `initialize`. */
function startClient(registry, capabilities) {
  for (const command of announcedCommands(capabilities)) {
    registry.register(command);
  }
}

// What `ebe lsp` answers, as far as commands go: to a client that says nothing, and to one
// that sent the extension's options (the server's own test of it is
// `commands_of_the_client_are_used_only_when_it_says_it_has_them`).
const silentAnswer = { executeCommandProvider: { commands: [SERVER_FETCH] } };
const toldAnswer = {};

test("a second project's server starts: no command is registered twice", () => {
  const registry = new Registry();
  // the extension's own commands, once
  for (const command of initializationOptions().clientCommands) {
    registry.register(command);
  }
  startClient(registry, toldAnswer);
  startClient(registry, toldAnswer);
  // what went wrong before: each server announced `ebe.fetch`
  const before = new Registry();
  startClient(before, silentAnswer);
  assert.throws(() => startClient(before, silentAnswer), /already exists/);
});

test("every server is started with the options", () => {
  assert.match(clientsTs, /initializationOptions: initializationOptions\(\)/);
  assert.deepEqual(initializationOptions(), {
    clientCommands: ["ebe.runTest", "ebe.debugTest", "ebe.runExample", "ebe.runDocTest", "ebe.fetchDependencies"],
    codicons: true,
  });
});

test("the commands the servers are told of are the extension's, registered once", () => {
  const declared = manifest.contributes.commands.map((c) => c.command);
  for (const command of initializationOptions().clientCommands) {
    assert.ok(declared.includes(command), `${command} is not declared in package.json`);
    const literal = [...extensionTs.matchAll(/registerCommand\(\s*"([^"]+)"/g)].filter((m) => m[1] === command).length;
    const named = command === FETCH_COMMAND ? [...extensionTs.matchAll(/registerCommand\(\s*FETCH_COMMAND\b/g)].length : 0;
    assert.equal(literal + named, 1, `${command} is registered ${literal + named} times in extension.ts`);
  }
  // the server's command is asked of a server, never registered: its name is free for the
  // language client of a server that was not told
  assert.ok(!declared.includes(SERVER_FETCH));
  assert.ok(!new RegExp(`registerCommand\\(\\s*"${SERVER_FETCH}"`).test(extensionTs));
  assert.notEqual(FETCH_COMMAND, SERVER_FETCH);
});

test("the names are the server's", () => {
  assert.deepEqual(LENS_COMMANDS, ["RUN_TEST", "DEBUG_TEST", "RUN_EXAMPLE", "RUN_DOC_TEST"].map(serverConst));
  assert.equal(FETCH_COMMAND, serverConst("CLIENT_FETCH"));
  assert.equal(SERVER_FETCH, serverConst("FETCH"));
  assert.match(lspRs, /"clientCommands"/);
  assert.match(lspRs, /"codicons"/);
});

test("a fetch is for the project named, else the one in front, else the only one", () => {
  assert.equal(fetchRoot("/work/app", "/work/tool", ["/work/app", "/work/tool"]), "/work/app");
  assert.equal(fetchRoot(undefined, "/work/tool", ["/work/app", "/work/tool"]), "/work/tool");
  assert.equal(fetchRoot(undefined, undefined, ["/work/app"]), "/work/app");
  assert.equal(fetchRoot(undefined, undefined, ["/work/app", "/work/tool"]), undefined);
  assert.equal(fetchRoot({ not: "a path" }, undefined, []), undefined);
});
