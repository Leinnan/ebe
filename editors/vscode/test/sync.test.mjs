// Keeps the extension in step with the compiler: every keyword and primitive type the
// compiler knows must be highlighted by the TextMate grammar, and every non-standard
// semantic token modifier the server sends must be declared in package.json. The Zed
// extension's styles for the server's semantic tokens are checked here too.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const extension = join(here, "..");
const repo = join(extension, "..", "..");

const read = (path) => readFileSync(path, "utf8");
const grammar = JSON.parse(read(join(extension, "syntaxes", "ebe.tmLanguage.json")));
const manifest = JSON.parse(read(join(extension, "package.json")));
const kindRs = read(join(repo, "crates", "ebe-syntax", "src", "kind.rs"));
const ideRs = read(join(repo, "crates", "ebe-ide", "src", "ide.rs"));

/** Every regex in the grammar's repository, so a word can be looked for. */
function grammarRegexes() {
  const out = [];
  const walk = (node) => {
    if (Array.isArray(node)) {
      node.forEach(walk);
    } else if (node && typeof node === "object") {
      for (const [key, value] of Object.entries(node)) {
        if ((key === "match" || key === "begin") && typeof value === "string") {
          out.push(new RegExp(value));
        } else {
          walk(value);
        }
      }
    }
  };
  walk(grammar.repository);
  return out;
}

function scopeOf(word) {
  // the scopes of the first rule (in grammar order) that matches the word on its own
  for (const include of grammar.patterns.map((p) => p.include.slice(1))) {
    const section = grammar.repository[include];
    const rules = section.begin ? [section] : section.patterns ?? [section];
    for (const rule of rules) {
      if (typeof rule.match !== "string") continue;
      const m = new RegExp(rule.match).exec(word);
      if (m && m.index === 0 && m[0].trim() === word) {
        return rule.name ?? Object.values(rule.captures ?? {})[0]?.name;
      }
    }
  }
  return undefined;
}

test("every compiler keyword is highlighted as a keyword", () => {
  const body = kindRs.slice(kindRs.indexOf("fn from_keyword"));
  const keywords = [...body.matchAll(/"(\w+)"\s*=>\s*\w+_KW/g)].map((m) => m[1]);
  assert.ok(keywords.length > 20, `found only ${keywords.length} keywords in kind.rs`);
  const expected = /^(keyword|storage|constant\.language|variable\.language)/;
  const missing = keywords.filter((k) => !expected.test(scopeOf(k) ?? ""));
  assert.deepEqual(missing, [], "keywords missing from syntaxes/ebe.tmLanguage.json");
});

test("every primitive type is highlighted", () => {
  const block = /const PRIMITIVES: &\[&str\] = &\[([^\]]*)\]/.exec(ideRs);
  assert.ok(block, "PRIMITIVES not found in crates/ebe-ide/src/ide.rs");
  const primitives = [...block[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
  const missing = primitives.filter((p) => !(scopeOf(p) ?? "").startsWith("support.type.primitive"));
  assert.deepEqual(missing, [], "primitives missing from syntaxes/ebe.tmLanguage.json");
});

test("non-standard semantic token modifiers are declared", () => {
  const block = /pub const MODIFIERS: &\[&str\] = &\[([^\]]*)\]/.exec(ideRs);
  assert.ok(block, "MODIFIERS not found in crates/ebe-ide/src/ide.rs");
  const modifiers = [...block[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
  const standard = new Set([
    "declaration", "definition", "readonly", "static", "deprecated", "abstract",
    "async", "modification", "documentation", "defaultLibrary",
  ]);
  const declared = new Set((manifest.contributes.semanticTokenModifiers ?? []).map((m) => m.id));
  const missing = modifiers.filter((m) => !standard.has(m) && !declared.has(m));
  assert.deepEqual(missing, [], "add these to contributes.semanticTokenModifiers");
});

test("semantic token types are all standard", () => {
  const block = /pub const LEGEND[^=]*=\s*&\[([\s\S]*?)\];/.exec(ideRs);
  assert.ok(block, "LEGEND not found in crates/ebe-ide/src/ide.rs");
  const types = [...block[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
  const standard = new Set([
    "namespace", "class", "enum", "interface", "struct", "typeParameter", "type", "parameter",
    "variable", "property", "enumMember", "decorator", "event", "function", "method", "macro",
    "label", "comment", "string", "keyword", "number", "regexp", "operator",
  ]);
  const declared = new Set((manifest.contributes.semanticTokenTypes ?? []).map((t) => t.id));
  const missing = types.filter((t) => !standard.has(t) && !declared.has(t));
  assert.deepEqual(missing, [], "add these to contributes.semanticTokenTypes");
});

test("the Zed extension has a style for every semantic token type", () => {
  const block = /pub const LEGEND[^=]*=\s*&\[([\s\S]*?)\];/.exec(ideRs);
  assert.ok(block, "LEGEND not found in crates/ebe-ide/src/ide.rs");
  const types = [...block[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
  assert.ok(types.length >= 17, `found only ${types.length} token types`);
  const rules = JSON.parse(read(join(repo, "editors", "zed", "languages", "ebe", "semantic_token_rules.json")));
  const styled = new Set(rules.filter((rule) => rule.style?.length > 0).map((rule) => rule.token_type));
  const missing = types.filter((t) => !styled.has(t));
  assert.deepEqual(missing, [], "add these to editors/zed/languages/ebe/semantic_token_rules.json");
  const unknown = [...styled].filter((t) => !types.includes(t));
  assert.deepEqual(unknown, [], "token types the server does not send");
});

test("grammar regexes compile", () => {
  assert.ok(grammarRegexes().length > 10);
});
