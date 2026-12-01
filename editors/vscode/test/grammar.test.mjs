import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import oniguruma from "vscode-oniguruma";
import textmate from "vscode-textmate";

const grammarUrl = new URL("../syntaxes/ebe.tmLanguage.json", import.meta.url);
const fixtureUrl = new URL("./grammar/sample.ebe", import.meta.url);
const wasmUrl = new URL("onig.wasm", import.meta.resolve("vscode-oniguruma"));

test("fallback highlighting matches the scopes marked in sample.ebe", async () => {
  const rawGrammar = textmate.parseRawGrammar(readFileSync(grammarUrl, "utf8"), grammarUrl.pathname);
  const wasm = readFileSync(wasmUrl);
  await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
  const registry = new textmate.Registry({
    onigLib: Promise.resolve(oniguruma),
    loadGrammar: async (scope) => scope === rawGrammar.scopeName ? rawGrammar : null,
  });

  const [header, ...lines] = readFileSync(fixtureUrl, "utf8").split(/\r?\n/);
  const scope = /^\/\/ SYNTAX TEST "([^"]+)" "[^"]+"$/.exec(header)?.[1];
  assert.equal(scope, rawGrammar.scopeName, "sample.ebe must declare the Ebe grammar scope");
  const grammar = await registry.loadGrammar(scope);
  assert.ok(grammar, `Could not load ${scope}`);

  let ruleStack = textmate.INITIAL;
  let tokens = [];
  let sourceLine = 0;
  let assertions = 0;
  for (const [index, line] of lines.entries()) {
    const marker = /^\/\/(\s*)(\^+|<-+)\s+(\S+)\s*$/.exec(line);
    if (!marker) {
      assert.doesNotMatch(line, /^\/\/\s*(\^|<-)/, `Invalid scope assertion at sample.ebe:${index + 2}`);
      ({ tokens, ruleStack } = grammar.tokenizeLine(line, ruleStack));
      sourceLine = index + 2;
      continue;
    }

    // Carets align with source columns. Left arrows start at column one, with a dash per column.
    const [, padding, arrow, expectedScope] = marker;
    const from = arrow.startsWith("<") ? 0 : 2 + padding.length;
    const to = from + (arrow.startsWith("<") ? arrow.length - 1 : arrow.length);
    const location = `sample.ebe:${sourceLine}:${from + 1} (assertion on line ${index + 2})`;
    const overlapping = tokens.filter((token) => token.startIndex < to && token.endIndex > from);
    assert.ok(overlapping.length > 0, `${location} expected ${expectedScope}, found no tokens`);
    for (const token of overlapping) {
      assert.ok(token.scopes.includes(expectedScope),
        `${location} expected ${expectedScope}, found ${token.scopes.join(" ")}`);
    }
    assertions++;
  }
  assert.ok(assertions > 0, "sample.ebe must contain scope assertions");
});
