#!/usr/bin/env node
/**
 * Checks the website's published text against the rules of STYLE.md that a script can check.
 *
 * It reads four kinds of text: the guides (`docs/`, README.md, CHANGELOG.md, the agent skill),
 * the text of the site's pages (`site/src`), and the doc comments of `core/` and `vendor/`
 * that become the API reference. Code blocks, inline code and generated C bindings are left out.
 *
 * Hits are counted per group (a markdown file, a page source, or a package directory) and
 * rule, and compared with `site/prose-baseline.json`. A group may not have more hits for a
 * rule than the baseline records; a group the baseline does not list may have none. So a
 * rewritten page stays clean, and the rest can only get better.
 *
 *   node scripts/prose-lint.mjs                  check against the baseline
 *   node scripts/prose-lint.mjs --update         write the current counts as the baseline
 *   node scripts/prose-lint.mjs --list <prefix>  print every hit in files under <prefix>
 *   node scripts/prose-lint.mjs --rule <id>      with --list, only that rule
 *   node scripts/prose-lint.mjs --summary        totals per rule and kind of text
 *
 * A line that has to break a rule (a quotation, a terminal transcript) carries
 * `prose-allow: <rule-id>` in a comment on the same line or the line before:
 * `<!-- prose-allow: em-dash -->` in markdown, `// prose-allow: em-dash` in a page source.
 */

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
export const BASELINE_PATH = path.join(REPO_ROOT, 'site', 'prose-baseline.json');

/** Stands in for inline code and doc links, so rules see a word where code was. */
const CODE = 'CODE';

// ---------------------------------------------------------------------------------------
// Rules

/**
 * Each rule has an id, a message, and either a `pattern` (a global regex run over each unit
 * of text) or a `test` function. `kinds` limits it to some kinds of text; `skipFiles` lists
 * the files and directories (as path prefixes) it does not apply to.
 */
export const RULES = [
  // Marketing language
  {
    id: 'zero-x',
    message: 'stock phrase "zero X": state what is absent, or cut it',
    pattern:
      /\bzero[- ](ceremony|boilerplate|friction|cost|overhead|config(uration)?|lifetimes?|lifetime[- ]\w+|macros?|proc[- ]macros?|runtime|derive|setup|dependencies|annotations?)\b/gi,
  },
  {
    id: 'hype',
    message: 'marketing word: make the claim with a number or an example',
    pattern:
      /\b(first[- ]class|batteries[- ]included|seamless(ly)?|effortless(ly)?|blazing(ly)?([- ]fast)?|lightning[- ]fast|ai[- ]native|out of the box|under the hood|turnkey|cutting[- ]edge|best[- ]in[- ]class|world[- ]class|game[- ]chang\w+|powerful|robust|lightweight|parity|honest(ly)?|instantly|instant (rebuilds?|feedback|lookups?|results?))\b/gi,
  },
  {
    id: 'em-dash',
    message: 'em dash: use a period, a comma, a colon before a list, or parentheses',
    pattern: /—/g,
  },
  {
    id: 'ampersand',
    message: '"&" in prose: write "and"',
    pattern: /(^|\s)&(amp;)?(?=\s)/g,
  },
  {
    id: 'arrow',
    message: 'arrow in text: the link is enough',
    pattern: /→/g,
    kinds: ['page'],
  },
  {
    id: 'arrow-link',
    message: 'arrow in link text: the link is enough',
    pattern: /\[[^\]]*→[^\]]*\]/g,
    kinds: ['markdown'],
  },
  // Constructions of the compressed style
  {
    id: 'what-definition',
    message: '"What …" as a definition: name the thing ("The number of …", "Returns …")',
    pattern: /(^|[.!:]\s+)What\s(?![^.?!]*\?)[^.?!]{3,}[.:]/g,
  },
  {
    id: 'inanimate-says',
    message: 'an object that "says": write returns, sets, accepts, reports',
    pattern:
      /\bsays?\s(so|yes|no|which|what|whether|how|when|where|otherwise)\b|\b(CODE|it|which|that|this)\ssays\b/g,
  },
  {
    id: 'gives-back',
    message: 'write "returns"',
    pattern: /\b(gives back|hands (back|out|over)|comes back (with|as))\b|\b(CODE|it|which|that) gives\b/g,
  },
  {
    id: 'paraphrase',
    message: 'a paraphrase of a standard term: see the word table in STYLE.md',
    pattern: /\b(see[- ]through|the frame before|light from all around|hand(s|ed|ing)? out|given back|unless (told|said))\b/gi,
  },
  {
    id: 'of-its-own',
    message: '"of its own": write "its own X", or cut it',
    pattern: /\bof (its|their|your|his|her|[\w`]+'s) own\b/gi,
  },
  {
    id: 'as-it-is',
    message: '"as it is" / "as X was": say what stays the same',
    pattern: /\bas (it|they) (is|are|was|were)(?=[.,;:)]|$| and\b| but\b| with\b| without\b| in\b| on\b)|\bas [\w`]+'s (is|was|are|were|did|does)\b/gi,
  },
  {
    id: 'as-other-library',
    message: 'defines Ebe by another library: describe the behavior (porting guides excepted)',
    pattern:
      /\bas (raylib|gamekit|bevy|engine3d(_sdl)?|rust|serde|glam|avian|lightyear|godot|monogame|unity)('s)? (did|does|do|had|has|was|is|drew|draws|had it)\b/gi,
    skipFiles: ['docs/porting-from-rust-bevy.md', 'docs/ebegine.md', 'vendor/raylib/'],
  },
  {
    id: 'a-for-per',
    message: '"a" meaning "per": write "per"',
    pattern:
      /\b(allocations?|bytes?|calls?|times|draws?|samples?|ms|kib|mib|pixels?|texels?|bits?|units?|instances?|entries) (a|an) (frame|vertex|pixel|second|tick|material|instance|call|byte|element|entity|line|file|thread|texel|step|sample|side|component|channel|unit|update)\b/gi,
  },
  {
    id: 'possessive-chain',
    message: 'chain of possessives or "of the … of the … of": restructure the sentence',
    pattern: /\b[\w`]+'s [\w`]+'s\b|\bof (the|a|an|its) [\w`-]+ of (the|a|an|its) [\w`-]+ of\b/gi,
  },
  {
    id: 'semicolon',
    message: 'semicolon joining clauses: write two sentences',
    pattern: /[A-Za-z0-9)'"\]]; (?=[a-z])/g,
  },
  {
    id: 'long-sentence',
    message: 'sentence over 40 words: split it',
    test: (unit) => {
      const hits = [];
      for (const sentence of splitSentences(unit)) {
        const words = sentence.split(/\s+/).filter((w) => /[A-Za-z0-9]/.test(w));
        if (words.length > 40) hits.push(`${words.slice(0, 8).join(' ')} … (${words.length} words)`);
      }
      return hits;
    },
  },
  // Spelling: American in prose
  {
    id: 'british-spelling',
    message: 'British spelling: use American (STYLE.md, "Spelling and names")',
    pattern: new RegExp(
      [
        '\\b(colour|flavour|behaviour|favour|honour|neighbour|harbour|labour|rumour|humour|vapour|armour|savour)(s|ed|ing|ful|less|able|hood|ly)?\\b',
        '\\bcentr(e|es|ed|ing)\\b',
        '\\b(metre|litre|fibre|theatre|calibre|lustre)s?\\b',
        '\\b(licence|defence|offence)s?\\b',
        '\\bgrey(s|ed|er|ish|scale)?\\b',
        '\\b(mis)?spelt\\b',
        '\\b(dial|cancel|label|model|travel|signal|level|marshal|tunnel|total|fuel|channel|counsel|pedal|panel|tunnel)l(ed|ing|er|ers)\\b',
        '\\b(un|re|de)?(normal|initial|optim|serial|monomorph|recogn|minim|maxim|organ|real|final|special|general|visual|synchron|custom|priorit|summar|categor|author|util|standard|parameter|token|sanit|material|random|quant|linear|raster|discret|vector|capital|central|local|memor|apolog|critic|character|harmon|stabil|equal|digit|amort|neutral|virtual|mobil|emphas|tessell|canonical|polymorph|anonym|lexical|fantas|sympath|stylis)is(e|es|ed|ing|ation|ations|er|ers|able)\\b',
        '\\banalys(e|ed|ing)\\b',
        '\\b(whilst|amongst|learnt|programmes?|judgement|acknowledgement|artefacts?|manoeuvres?)\\b',
        '\\bfulfil(s|ment)?\\b',
        '\\bfor ever\\b',
      ].join('|'),
      'gi',
    ),
  },
  // Names
  {
    id: 'names',
    message: 'name written another way than STYLE.md\'s table (SDL3, macOS, arm64, x86-64, hot reload)',
    pattern:
      /\bSDL 3\b|\bWeb GPU\b|\bWebgpu\b|\b(MacOS|Macos|MacOs|OSX|OS X)\b|\b(aarch64|x86_64|amd64)\b|\bhot[- ]reloading\b|\b(the|Ebe's) standard library\b/g,
  },
  {
    id: 'units',
    message: 'number and unit: put a space between them, and use KiB/MiB/GiB',
    pattern: /\b\d+(\.\d+)?(ms|µs|ns|MiB|KiB|GiB)\b|\b\d+(\.\d+)? ?(KB|MB|GB)\b/g,
  },
  // Headings
  {
    id: 'title-case',
    message: 'heading in title case: use sentence case',
    test: (unit, meta) => (meta.heading && isTitleCase(unit) ? [unit.slice(0, 60)] : []),
  },
];

const PROPER = new Set(
  `Ebe Rust Bevy LLVM Cranelift WebGPU WebAssembly SDL3 SDL Zed VS Code Windows Linux macOS iOS
  Android C C++ ObjC Objective-C Cargo Git GitHub JSON TOML RON MCP LSP raylib Box3D Dear ImGui
  Xcode Gradle Odin Zig Emscripten Pagefind Claude Lua Yarn Spinner Tracy QUIC HTTP HTTPS TLS
  WebSocket AppKit GTK Win32 ECS glTF PBR TAA API APIs CLI Unix POSIX Perfetto Apple Silicon
  Homebrew Visual Studio Unicode UTF-8 Avian Flecs Neovim Helix Emacs Markdown AGENTS.md
  SKILL.md DWARF CodeView MSVC AppImage APK SHA256SUMS WGSL GLSL GPU CPU SIMD NAT P2P
  Steam Sponza Phosphor FreeType X11 Wayland OpenGL Vulkan Metal DirectX JavaScript TypeScript
  Python Go Swift Kotlin Java Bevy's Rust's Odin's Ebe's I II III IV CODE`.split(/\s+/),
);

/** A heading is in title case when two or more of its later words are capitalized common words. */
export function isTitleCase(text) {
  const words = text
    .replace(/[()[\]:,.!?"'`]/g, ' ')
    .split(/\s+/)
    .filter(Boolean);
  let capitals = 0;
  for (const word of words.slice(1)) {
    if (word.length < 3 || PROPER.has(word) || /\d/.test(word) || /^[A-Z0-9_-]+$/.test(word)) continue;
    if (/^[A-Z][a-z]/.test(word)) capitals += 1;
  }
  return capitals >= 2;
}

/** Splits a unit of text into sentences, keeping abbreviations such as "e.g." together. */
export function splitSentences(text) {
  return text
    .replace(/\b(e\.g|i\.e|etc|vs|cf|Dr|Mr|Ms)\./g, '$1')
    .split(/(?<=[.!?])\s+(?=[A-Z"(`])/)
    .map((s) => s.trim())
    .filter(Boolean);
}

// ---------------------------------------------------------------------------------------
// Extracting text

/**
 * A unit is a paragraph, list item, table cell, heading or string of a page:
 * `{ text, line, heading?, allow: Set<rule-id> }`.
 */

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", '#39': "'", nbsp: ' ', rsquo: '’', lsquo: '‘', mdash: '—', ndash: '–', rarr: '→', hellip: '…' };

/** Decodes HTML entities, replaces inline code, doc links and URLs with CODE, and drops emphasis. */
export function cleanInline(text) {
  return text
    .replace(/&(#39|[a-z]+);/g, (m, name) => ENTITIES[name] ?? m)
    .replace(/``[^`]+``|`[^`]*`/g, CODE)
    .replace(/\]\([^)]*\)/g, ']')
    .replace(/\[([A-Za-z_][\w]*(::[\w]+)*(::)?)\]/g, CODE)
    .replace(/<\/?[a-z][^>]*>/gi, ' ')
    .replace(/https?:\/\/\S+/g, CODE)
    .replace(/\*\*|__/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Whether a unit has words besides code. */
const hasWords = (text) => /[A-Za-z]/.test(text.replace(/\bCODE\b/g, ''));

function allowsIn(line) {
  const out = new Set();
  const m = line?.match(/prose-allow:\s*([\w, -]+)/);
  if (m) for (const id of m[1].split(/[\s,]+/)) if (id) out.add(id.replace(/-->$/, ''));
  return out;
}

/** The units of a markdown document, without code blocks, HTML comments or link targets. */
export function markdownUnits(source) {
  const lines = source.split('\n');
  const units = [];
  let fence = null;
  let current = null;
  const flush = () => {
    if (current && current.parts.length) {
      const text = cleanInline(current.parts.join(' '));
      if (hasWords(text)) units.push({ text, line: current.line, heading: current.heading, allow: current.allow });
    }
    current = null;
  };
  for (let i = 0; i < lines.length; i += 1) {
    const raw = lines[i];
    const trimmed = raw.trim();
    const fenceMatch = trimmed.match(/^(```+|~~~+)/);
    if (fence) {
      if (fenceMatch && trimmed.startsWith(fence)) fence = null;
      continue;
    }
    if (fenceMatch) {
      flush();
      fence = fenceMatch[1];
      continue;
    }
    if (/^<!--.*-->$/.test(trimmed) && !/prose-allow/.test(trimmed)) continue;
    if (trimmed === '' || /^<!--/.test(trimmed)) {
      flush();
      continue;
    }
    if (/^ {4,}\S/.test(raw) && !current) continue; // indented code block
    const allow = new Set([...allowsIn(raw), ...allowsIn(lines[i - 1])]);
    const heading = trimmed.match(/^#{1,6}\s+(.*)$/);
    if (heading) {
      flush();
      current = { parts: [heading[1]], line: i + 1, heading: true, allow };
      flush();
      continue;
    }
    if (/^\|/.test(trimmed)) {
      flush();
      if (/^\|[\s:|-]+\|?$/.test(trimmed)) continue;
      for (const cell of trimmed.replace(/^\||\|$/g, '').split(/(?<!\\)\|/)) {
        const text = cleanInline(cell);
        if (hasWords(text)) units.push({ text, line: i + 1, allow });
      }
      continue;
    }
    if (/^([-*+]|\d+[.)])\s+/.test(trimmed)) {
      flush();
      current = { parts: [trimmed.replace(/^([-*+]|\d+[.)])\s+/, '')], line: i + 1, allow };
      continue;
    }
    if (!current) current = { parts: [], line: i + 1, allow };
    for (const id of allow) current.allow.add(id);
    current.parts.push(trimmed.replace(/^>\s?/, ''));
  }
  flush();
  return units;
}

/** The units of the `///` and `//!` comments of an Ebe source, as markdown. */
export function docCommentUnits(source) {
  const lines = source.split('\n');
  const units = [];
  let block = [];
  let start = 0;
  const flush = () => {
    if (block.length) {
      for (const unit of markdownUnits(block.join('\n'))) units.push({ ...unit, line: unit.line + start });
    }
    block = [];
  };
  for (let i = 0; i < lines.length; i += 1) {
    const m = lines[i].match(/^\s*\/\/[/!](?![/!])\s?(.*)$/);
    if (m) {
      if (!block.length) start = i;
      block.push(m[1]);
    } else {
      flush();
    }
  }
  flush();
  return units;
}

const TEXT_ATTRIBUTES = /\b(alt|aria-label|title|placeholder)="([^"]*)"/g;

/** Whether a string literal of a page source is code, a class list, a path or a selector. */
function looksLikeCode(text) {
  if (/\n/.test(text) && /(^|\n)\s*(fn |use |let |pub |#\[|extern |struct |enum |impl |trait |const |\$ |# |import |\[|ebe |cargo |npm |cd |git |curl |brew |export |mkdir |code |irm |\{|\})/.test(text)) {
    return true;
  }
  const tokens = text.trim().split(/\s+/);
  if (tokens.length < 3) return true;
  if (tokens.every((t) => /^[a-z0-9]+(-[a-z0-9]+)+$|^[a-z]{1,4}$|^\$\{CODE\}$/.test(t))) return true;
  if (/^[.#[]|^data-|=>|function\s*\(|^\/|^https?:/.test(text.trim())) return true;
  return false;
}

/** String literals of TypeScript or Astro frontmatter that hold prose, with their lines. */
export function stringLiteralUnits(source, lineOffset = 0) {
  const units = [];
  const lines = source.split('\n');
  const re = /(\/\*[\s\S]*?\*\/)|(^|[^:\\])(\/\/[^\n]*)|'((?:[^'\\\n]|\\.)*)'|"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`/gm;
  let m;
  while ((m = re.exec(source))) {
    if (m[1] || m[3]) continue; // comment
    const value = m[4] ?? m[5] ?? m[6];
    if (value === undefined) continue;
    const before = source.slice(Math.max(0, m.index - 40), m.index);
    if (/(querySelector(All)?|classList\.\w+|[gs]etAttribute|closest|matches|addEventListener|import|from|require)\s*\(?\s*$/.test(before)) continue;
    const text = value.replace(/\$\{[^}]*\}/g, CODE).replace(/\\n/g, '\n');
    if (looksLikeCode(text)) continue;
    const line = lineOffset + source.slice(0, m.index).split('\n').length;
    const allow = new Set([...allowsIn(lines[line - lineOffset - 1]), ...allowsIn(lines[line - lineOffset - 2])]);
    const before80 = source.slice(Math.max(0, m.index - 80), m.index);
    const heading = /\b(title|headline|label|kicker|navTitle)\s*:\s*$/.test(before80);
    const cleaned = cleanInline(text);
    if (/[A-Za-z]{2,} [A-Za-z]{2,}/.test(cleaned)) units.push({ text: cleaned, line, heading, allow });
  }
  return units;
}

/** Removes balanced `{…}` expressions from Astro markup, returning them separately. */
function splitExpressions(template) {
  let out = '';
  const expressions = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < template.length; i += 1) {
    const ch = template[i];
    if (ch === '{') {
      if (depth === 0) start = i;
      depth += 1;
    } else if (ch === '}' && depth > 0) {
      depth -= 1;
      if (depth === 0) {
        expressions.push({ text: template.slice(start + 1, i), offset: start + 1 });
        out += ' CODE ';
        continue;
      }
    }
    if (depth === 0) out += ch;
    else if (ch === '\n') out += '\n';
  }
  return { markup: out, expressions };
}

const INLINE_TAGS = /^(a|strong|em|b|i|span|kbd|abbr|small|sup|sub|mark|br)$/i;

/** The units of an Astro component: frontmatter strings, markup text and text attributes. */
export function astroUnits(source) {
  const units = [];
  let body = source;
  let offset = 0;
  const fm = source.match(/^---\n([\s\S]*?)\n---\n/);
  if (fm) {
    units.push(...stringLiteralUnits(fm[1], 1));
    offset = fm[0].split('\n').length - 1;
    body = source.slice(fm[0].length);
  }
  // `prose-allow` comments are read from the source before comments are blanked out.
  const rawLines = body.split('\n');
  // Keep line numbers: blank out styles, scripts and comments instead of deleting them.
  const blank = (s) => s.replace(/[^\n]/g, ' ');
  body = body
    .replace(/<style[\s\S]*?<\/style>/g, blank)
    .replace(/<script[\s\S]*?<\/script>/g, blank)
    .replace(/<!--[\s\S]*?-->/g, blank);
  const { markup, expressions } = splitExpressions(body);
  for (const expr of expressions) {
    const line = offset + body.slice(0, expr.offset).split('\n').length - 1;
    units.push(...stringLiteralUnits(expr.text, line));
  }
  const lines = rawLines;
  let m;
  while ((m = TEXT_ATTRIBUTES.exec(markup))) {
    const text = cleanInline(m[2]);
    const line = offset + markup.slice(0, m.index).split('\n').length;
    if (/[A-Za-z]{2,} [A-Za-z]{2,}/.test(text)) units.push({ text, line, allow: allowsIn(lines[line - offset - 1]) });
  }
  // Text: inline tags vanish, block tags end a unit; headings are marked.
  const tokenRe = /<\/?([a-zA-Z][\w-]*)[^>]*>|([^<]+)/g;
  let current = null;
  let inHeading = false;
  const flush = () => {
    if (current) {
      const text = cleanInline(current.parts.join('')).replace(/^CODE$/, '');
      if (/[A-Za-z]{2,}/.test(text) && text !== CODE) units.push({ text, line: current.line, heading: current.heading, allow: current.allow });
    }
    current = null;
  };
  while ((m = tokenRe.exec(markup))) {
    if (m[1]) {
      const closing = m[0].startsWith('</');
      if (m[1].toLowerCase() === 'code' && !closing) {
        const end = markup.indexOf('</code>', tokenRe.lastIndex);
        if (end !== -1) {
          if (!current) {
            const line = offset + markup.slice(0, m.index).split('\n').length;
            current = { parts: [], line, heading: inHeading, allow: new Set([...allowsIn(lines[line - offset - 1]), ...allowsIn(lines[line - offset - 2])]) };
          }
          current.parts.push(CODE);
          tokenRe.lastIndex = end + '</code>'.length;
        }
        continue;
      }
      if (INLINE_TAGS.test(m[1])) continue;
      flush();
      inHeading = /^h[1-6]$/i.test(m[1]) && !closing;
      if (!closing && /class="[^"]*section-kicker/.test(m[0])) inHeading = true;
      continue;
    }
    const text = m[2];
    if (!/\S/.test(text)) {
      if (/\n\s*\n/.test(text)) flush();
      continue;
    }
    const line = offset + markup.slice(0, m.index + text.search(/\S/)).split('\n').length;
    if (!current) current = { parts: [], line, heading: inHeading, allow: new Set([...allowsIn(lines[line - offset - 1]), ...allowsIn(lines[line - offset - 2])]) };
    current.parts.push(text);
  }
  flush();
  return units;
}

// ---------------------------------------------------------------------------------------
// Files

const PAGE_LIB_FILES = new Set([
  'site/src/lib/benchmarks.ts',
  'site/src/lib/comparisons.ts',
  'site/src/lib/guides.ts',
  'site/src/lib/playground-presets.ts',
  'site/src/lib/showcase.ts',
  'site/src/docs.manifest.ts',
]);

function gitFiles() {
  return execFileSync('git', ['ls-files', '-co', '--exclude-standard'], { cwd: REPO_ROOT, encoding: 'utf8' })
    .split('\n')
    .filter(Boolean);
}

/** Whether an Ebe source is generated or test code, whose comments are not in the reference. */
function skipEbe(file, source) {
  if (/(^|\/)(sys|tests|examples)\//.test(file) || /(^|\/)sys\.ebe$/.test(file) || /_test\.ebe$/.test(file)) return true;
  return /generated/i.test(source.split('\n', 5).join('\n'));
}

/** The kind of a file's text, or null when the site does not publish it. */
export function kindOf(file) {
  if (file.startsWith('docs/review/')) return null; // review notes, not published
  if (/^docs\/.*\.md$/.test(file) || ['README.md', 'CHANGELOG.md', 'skills/ebe/SKILL.md'].includes(file)) return 'markdown';
  if (/^site\/src\/content\/.*\.mdx?$/.test(file)) return 'markdown';
  if (/^site\/src\/(components|layouts|pages)\/.*\.astro$/.test(file)) return 'page';
  if (/^site\/src\/(pages|scripts)\/.*\.ts$/.test(file) || PAGE_LIB_FILES.has(file)) return 'page';
  if (/^(core|vendor)\/.*\.ebe$/.test(file)) return 'doc';
  return null;
}

/** The baseline group of a file: the file for guides and pages, its package for doc comments. */
export function groupOf(file) {
  if (!file.endsWith('.ebe')) return file;
  const parts = file.split('/');
  if (parts[0] === 'core') return parts.length > 2 ? `core/${parts[1]}` : 'core';
  if (parts[0] === 'vendor') {
    if (parts[1] === 'ebegine' && parts[2] === 'src' && parts.length > 4) return `vendor/ebegine/${parts[3]}`;
    return `vendor/${parts[1]}`;
  }
  return file;
}

export function unitsOf(file, source) {
  switch (kindOf(file)) {
    case 'markdown':
      return markdownUnits(source);
    case 'page':
      return file.endsWith('.astro') ? astroUnits(source) : stringLiteralUnits(source);
    case 'doc':
      return docCommentUnits(source);
    default:
      return [];
  }
}

/** Every hit of the rules in one file's text: `{ file, line, rule, match }`. */
export function lintSource(file, source) {
  const kind = kindOf(file);
  if (!kind) return [];
  if (kind === 'doc' && skipEbe(file, source)) return [];
  const hits = [];
  for (const unit of unitsOf(file, source)) {
    for (const rule of RULES) {
      if (rule.kinds && !rule.kinds.includes(kind)) continue;
      if (rule.skipFiles?.some((skip) => file.startsWith(skip))) continue;
      if (unit.allow?.has(rule.id)) continue;
      if (rule.test) {
        for (const match of rule.test(unit.text, unit)) hits.push({ file, line: unit.line, rule: rule.id, match });
        continue;
      }
      rule.pattern.lastIndex = 0;
      let m;
      while ((m = rule.pattern.exec(unit.text))) {
        hits.push({ file, line: unit.line, rule: rule.id, match: m[0].trim() });
        if (m[0] === '') rule.pattern.lastIndex += 1;
      }
    }
  }
  return hits;
}

export function lintRepository() {
  const hits = [];
  for (const file of gitFiles()) {
    if (!kindOf(file)) continue;
    const full = path.join(REPO_ROOT, file);
    if (!fs.existsSync(full)) continue;
    hits.push(...lintSource(file, fs.readFileSync(full, 'utf8')));
  }
  return hits;
}

/** Counts per group and rule, with groups and rules sorted so the file diffs well. */
export function countHits(hits) {
  const counts = {};
  for (const hit of hits) {
    const group = groupOf(hit.file);
    counts[group] ??= {};
    counts[group][hit.rule] = (counts[group][hit.rule] ?? 0) + 1;
  }
  const sorted = {};
  for (const group of Object.keys(counts).sort()) {
    sorted[group] = {};
    for (const rule of Object.keys(counts[group]).sort()) sorted[group][rule] = counts[group][rule];
  }
  return sorted;
}

/** The groups and rules whose counts are above the baseline: `[{ group, rule, count, allowed }]`. */
export function compareWithBaseline(counts, baseline) {
  const over = [];
  for (const [group, rules] of Object.entries(counts)) {
    for (const [rule, count] of Object.entries(rules)) {
      const allowed = baseline[group]?.[rule] ?? 0;
      if (count > allowed) over.push({ group, rule, count, allowed });
    }
  }
  return over;
}

// ---------------------------------------------------------------------------------------
// Command line

function main(argv) {
  const args = argv.slice(2);
  const flag = (name) => args.includes(name);
  const value = (name) => {
    const i = args.indexOf(name);
    return i === -1 ? undefined : args[i + 1];
  };
  const hits = lintRepository();
  const counts = countHits(hits);

  if (flag('--list')) {
    const prefix = value('--list') ?? '';
    const rule = value('--rule');
    const shown = hits.filter((h) => h.file.startsWith(prefix) && (!rule || h.rule === rule));
    for (const h of shown) console.log(`${h.file}:${h.line}  ${h.rule}  ${h.match}`);
    console.log(`${shown.length} hits`);
    return 0;
  }

  if (flag('--summary')) {
    const totals = {};
    for (const h of hits) {
      const kind = kindOf(h.file);
      totals[h.rule] ??= { markdown: 0, page: 0, doc: 0 };
      totals[h.rule][kind] += 1;
    }
    console.log(`${'rule'.padEnd(20)}${'guides'.padStart(9)}${'pages'.padStart(9)}${'docs'.padStart(9)}`);
    for (const rule of RULES) {
      const t = totals[rule.id] ?? { markdown: 0, page: 0, doc: 0 };
      console.log(`${rule.id.padEnd(20)}${String(t.markdown).padStart(9)}${String(t.page).padStart(9)}${String(t.doc).padStart(9)}`);
    }
    console.log(`${hits.length} hits in total`);
    return 0;
  }

  if (flag('--update')) {
    fs.writeFileSync(BASELINE_PATH, `${JSON.stringify(counts, null, 2)}\n`);
    console.log(`Wrote ${path.relative(REPO_ROOT, BASELINE_PATH)}: ${hits.length} hits in ${Object.keys(counts).length} groups.`);
    return 0;
  }

  const baseline = fs.existsSync(BASELINE_PATH) ? JSON.parse(fs.readFileSync(BASELINE_PATH, 'utf8')) : {};
  const over = compareWithBaseline(counts, baseline);
  if (over.length) {
    console.error('Prose check failed: these texts break STYLE.md more often than the baseline allows.\n');
    for (const o of over) {
      const message = RULES.find((r) => r.id === o.rule)?.message ?? '';
      console.error(`${o.group}: ${o.rule} ${o.count} (baseline ${o.allowed}): ${message}`);
      const groupHits = hits.filter((h) => groupOf(h.file) === o.group && h.rule === o.rule);
      for (const h of groupHits.slice(0, 20)) console.error(`  ${h.file}:${h.line}  ${h.match}`);
      if (groupHits.length > 20) console.error(`  … and ${groupHits.length - 20} more`);
    }
    console.error('\nFix the text, or mark a deliberate exception with `prose-allow: <rule>`.');
    return 1;
  }
  let lower = 0;
  for (const [group, rules] of Object.entries(baseline)) {
    for (const [rule, allowed] of Object.entries(rules)) if ((counts[group]?.[rule] ?? 0) < allowed) lower += 1;
  }
  console.log(
    `Prose check passed: ${hits.length} known hits, none above the baseline.` +
      (lower ? ` ${lower} counts went down; run with --update to lower the baseline.` : ''),
  );
  return 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exit(main(process.argv));
}
