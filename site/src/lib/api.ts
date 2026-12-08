/**
 * The API reference's data, as `ebe doc --libraries --format json` writes it (the format is
 * described at the top of crates/ebe-doc/src/json.rs), and the one place that turns its ids
 * into URLs.
 *
 * The data is read with `fs`, once per build, from the directory `astro.config.mjs` chose
 * (`EBE_API_DIR`: `site/.api` after `npm run api`, else the committed fixture). It is not
 * a content collection: the content layer would serialise all of it into its store.
 */
import fs from 'node:fs';
import path from 'node:path';
import { GITHUB_BLOB_BASE, GITHUB_TREE_BASE, withBase } from './url';
import { rewriteDocHref } from './doc-links';
import { apiPathOf } from './symbol-search';

export type ApiPiece = [string, string | null];
export type ApiKind = 'struct' | 'enum' | 'trait' | 'prim' | 'fn' | 'const' | 'static' | 'type';

export interface ApiSource {
  file: string;
  line: number;
}

export interface ApiMember {
  id: string;
  name: string;
  signature: ApiPiece[];
  platforms?: string[];
  doc?: string;
  doc_html?: string;
  summary?: string;
  fields?: ApiMember[];
}

export interface ApiImpl {
  signature: ApiPiece[];
  trait?: string;
  type?: string;
  negative?: boolean;
  source?: ApiSource;
}

export interface ApiItem {
  id: string;
  name: string;
  kind: ApiKind;
  path: string;
  signature: ApiPiece[];
  doc?: string;
  doc_html?: string;
  summary?: string;
  source?: ApiSource;
  cfg?: string[];
  /** In docs merged from several systems: the systems that have the item, when not all do. */
  platforms?: string[];
  extern?: boolean;
  provided?: boolean;
  generated?: boolean;
  fields?: ApiMember[];
  variants?: ApiMember[];
  methods?: ApiItem[];
  impls?: ApiImpl[];
  implementors?: ApiImpl[];
}

export interface ApiFile {
  path: string;
  doc_html?: string;
  generated?: boolean;
  items: string[];
}

export interface ApiPackage {
  id: string;
  name: string;
  library: string;
  doc?: string;
  doc_html?: string;
  summary?: string;
  files: ApiFile[];
  items: ApiItem[];
}

export interface ApiPackageSummary {
  id: string;
  name: string;
  library: string;
  summary?: string;
  summary_html?: string;
  counts: Partial<Record<ApiKind, number>>;
  coverage: [number, number];
  generated?: boolean;
  platform_specific?: boolean;
}

export interface ApiLibrary {
  name: string;
  version?: string;
  description?: string;
  dir?: string;
  readme_html?: string;
  deps: string[];
  /** The programs of its `examples/` folder. */
  examples?: ApiExample[];
}

/** A program of a library's `examples/` folder, run with `ebe run --example <name>`. */
export interface ApiExample {
  /** `raylib/example.flappy`: its page. */
  id: string;
  name: string;
  doc?: string;
  doc_html?: string;
  summary?: string;
  /** The command as seen from the directory `ebe doc` ran in. */
  command: string;
  /** The one with `main` first; `html` is the code coloured, with `ebe:` links. */
  files: Array<{ path: string; source: string; html: string }>;
  output?: string;
}

export interface ApiManifest {
  schema: number;
  generator: string;
  target: string;
  name: string;
  version: string;
  libraries: ApiLibrary[];
  packages: ApiPackageSummary[];
}

/** A page of the API reference: a package, or a type, trait or primitive type. */
export type ApiPage =
  | { kind: 'package'; id: string; pkg: ApiPackage; summary: ApiPackageSummary }
  | { kind: 'item'; id: string; pkg: ApiPackage; summary: ApiPackageSummary; item: ApiItem }
  | { kind: 'example'; id: string; pkg: ApiPackage; summary: ApiPackageSummary; library: ApiLibrary; example: ApiExample };

export interface ApiData {
  dir: string;
  manifest: ApiManifest;
  libraries: Map<string, ApiLibrary>;
  summaries: Map<string, ApiPackageSummary>;
  packages: Map<string, ApiPackage>;
  pages: Map<string, ApiPage>;
}

/** The schema this site reads; `ebe doc` raises it when an old reader would misread the data. */
export const API_SCHEMA = 1;

export const TYPE_KINDS: ReadonlySet<string> = new Set(['struct', 'enum', 'trait', 'prim']);

/** Where the data is: what astro.config.mjs chose, or the fixture next to this file's site. */
export function apiDataDir(): string {
  const dir = process.env.EBE_API_DIR;
  if (dir) return dir;
  return path.resolve(process.cwd(), 'src/api-fixture');
}

let cache: ApiData | undefined;

function readJson<T>(file: string): T {
  return JSON.parse(fs.readFileSync(file, 'utf8')) as T;
}

/** Everything about the API reference, read once. */
export function loadApi(): ApiData {
  if (cache) return cache;
  const dir = apiDataDir();
  const jsonDir = path.join(dir, 'json');
  const manifest = readJson<ApiManifest>(path.join(jsonDir, 'manifest.json'));
  if (manifest.schema !== API_SCHEMA) {
    throw new Error(
      `${jsonDir}/manifest.json has schema ${manifest.schema}; this site reads schema ${API_SCHEMA}. Run \`npm run api\` with a matching ebe, or update src/lib/api.ts.`,
    );
  }
  const libraries = new Map(manifest.libraries.map((library) => [library.name, library]));
  const summaries = new Map(manifest.packages.map((summary) => [summary.id, summary]));
  const packages = new Map<string, ApiPackage>();
  const pages = new Map<string, ApiPage>();
  for (const summary of manifest.packages) {
    const file = path.join(jsonDir, 'pkg', `${summary.id || '-root'}.json`);
    const pkg = readJson<ApiPackage>(file);
    packages.set(pkg.id, pkg);
    pages.set(pkg.id, { kind: 'package', id: pkg.id, pkg, summary });
    for (const item of pkg.items) {
      if (TYPE_KINDS.has(item.kind) && !item.id.includes('#')) {
        pages.set(item.id, { kind: 'item', id: item.id, pkg, summary, item });
      }
    }
  }
  // an example's page sits below its library's top package
  for (const library of manifest.libraries) {
    const pkg = packages.get(library.name);
    const summary = summaries.get(library.name);
    if (!pkg || !summary) continue;
    for (const example of library.examples ?? []) {
      pages.set(example.id, { kind: 'example', id: example.id, pkg, summary, library, example });
    }
  }
  cache = { dir, manifest, libraries, summaries, packages, pages };
  return cache;
}

// --- Ids and URLs ---------------------------------------------------------------------

/** The page part of an id: `core/struct.Vec` of `core/struct.Vec#method.push`. */
export function pageOf(id: string): string {
  const hash = id.indexOf('#');
  return hash === -1 ? id : id.slice(0, hash);
}

/** The site path of an id, without the base: `/api/core/struct.Vec/#method.push`. */
export const apiPath = apiPathOf;

/** The URL of an id, base included. */
export function apiUrl(id: string): string {
  return withBase(apiPath(id));
}

/** The markdown twin of a page: `/api/core/struct.Vec.md`; the catalog's is `/api.md`. */
export function apiMarkdownPath(pageId: string): string {
  return pageId ? `/api/${pageId}.md` : '/api.md';
}

/** The anchor of an id on its page: `method.push`. */
export function anchorOf(id: string): string {
  const hash = id.indexOf('#');
  return hash === -1 ? '' : id.slice(hash + 1);
}

// --- HTML ----------------------------------------------------------------------------

const ESCAPES: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

export function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

/** Whether an id is on a page of this reference (the fixture describes only a few). */
export function hasPage(id: string): boolean {
  return loadApi().pages.has(pageOf(id));
}

/**
 * Turns the `ebe:<id>` links of the generator's HTML into the site's URLs. A link to a page
 * the data does not have keeps its text and loses the link.
 */
export function rewriteEbeLinks(html: string | undefined): string {
  if (!html) return '';
  return html.replace(/<a href="ebe:([^"]*)">([\s\S]*?)<\/a>/g, (_whole, raw: string, inner: string) => {
    const id = raw.replace(/&amp;/g, '&');
    return hasPage(id) ? `<a href="${escapeHtml(apiUrl(id))}">${inner}</a>` : inner;
  }).replace(/href="ebe:[^"]*"/g, 'href="#"');
}

const KEYWORDS =
  /\b(?:pub|fn|struct|enum|trait|impl|for|where|const|static|extern|unchecked|dyn|mut|self|Self|type|send|sync|use|as|let|true|false)\b/;
const TOKEN = new RegExp(
  [
    /\/\*[\s\S]*?\*\/|\/\/[^\n]*/.source, // comment
    /"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'/.source, // string or char
    /#!?\[[^\]\n]*\]/.source, // attribute
    /\b\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?(?:[iuf](?:8|16|32|64|size))?\b/.source, // number
    KEYWORDS.source,
  ]
    .map((source) => `(${source})`)
    .join('|'),
  'g',
);
const TOKEN_CLASSES = ['cm', 'st', 'at', 'nu', 'kw'];

/** Highlights the text of a declaration with the classes doc comments' code uses. */
export function highlightDeclaration(text: string): string {
  let out = '';
  let last = 0;
  for (const match of text.matchAll(TOKEN)) {
    const index = match.index ?? 0;
    out += escapeHtml(text.slice(last, index));
    const group = match.slice(1).findIndex((g) => g !== undefined);
    out += `<span class="${TOKEN_CLASSES[group]}">${escapeHtml(match[0])}</span>`;
    last = index + match[0].length;
  }
  return out + escapeHtml(text.slice(last));
}

/** A declaration's pieces as HTML: linked names, highlighted text. */
export function signatureHtml(pieces: ApiPiece[]): string {
  return pieces
    .map(([text, id]) =>
      id && hasPage(id)
        ? `<a href="${escapeHtml(apiUrl(id))}" class="ty">${escapeHtml(text)}</a>`
        : highlightDeclaration(text),
    )
    .join('');
}

/** A declaration on one line, as plain text: for compact rows. */
export function signatureText(pieces: ApiPiece[]): string {
  return pieces
    .map(([text]) => text)
    .join('')
    .replace(/\s*\n\s*/g, ' ');
}

// --- Repository -------------------------------------------------------------------------

/**
 * The repository path of a logical source file: `core/vec.ebe` is in the repository as it
 * is; `raylib/draw.ebe` is in the library's `src/`, at the library's `dir` (written from
 * site/api-workspace): `vendor/raylib/src/draw.ebe`.
 */
export function repoPathOf(file: string): string {
  const slash = file.indexOf('/');
  const library = slash === -1 ? file : file.slice(0, slash);
  const rest = slash === -1 ? '' : file.slice(slash + 1);
  const dir = loadApi().libraries.get(library)?.dir;
  if (!dir) return file;
  return path.posix.join(libraryRepoDir(dir), 'src', rest);
}

/** A library's directory in the repository, from its `dir` relative to site/api-workspace. */
export function libraryRepoDir(dir: string): string {
  return path.posix.normalize(path.posix.join('site/api-workspace', dir));
}

/** The line of a declaration on GitHub. */
export function sourceUrl(source: ApiSource | undefined): string | undefined {
  if (!source) return undefined;
  return `${GITHUB_BLOB_BASE}/${repoPathOf(source.file)}#L${source.line}`;
}

/** What runs an example from the top of the repository: `cd vendor/raylib && ebe run --example flappy`. */
export function exampleCommand(library: ApiLibrary, example: ApiExample): string {
  if (!library.dir) return example.command;
  return `cd ${libraryRepoDir(library.dir)} && ebe run --example ${example.name}`;
}

/** An example's main file on GitHub. */
export function exampleSourceUrl(library: ApiLibrary, example: ApiExample): string | undefined {
  const file = example.files[0]?.path;
  if (!file || !library.dir) return undefined;
  return `${GITHUB_BLOB_BASE}/${path.posix.join(libraryRepoDir(library.dir), file)}`;
}

/** The directory of a package's sources on GitHub. */
export function packageSourceUrl(pkg: ApiPackage): string | undefined {
  const file = pkg.files[0]?.path;
  if (!file) return undefined;
  return `${GITHUB_TREE_BASE}/${path.posix.dirname(repoPathOf(file))}`;
}

/**
 * A library README's HTML with its relative links made to work on the site: another
 * library's directory goes to its API page, a guide to its page, anything else to GitHub.
 */
export function readmeHtml(library: ApiLibrary): string {
  if (!library.readme_html || !library.dir) return '';
  const data = loadApi();
  const libraryDir = libraryRepoDir(library.dir);
  const libraryDirs = new Map(
    [...data.libraries.values()]
      .filter((l) => l.dir && data.packages.has(l.name))
      .map((l) => [libraryRepoDir(l.dir as string), l.name]),
  );
  return library.readme_html.replace(/href="([^"]*)"/g, (whole, raw: string) => {
    const href = raw.replace(/&amp;/g, '&');
    if (!href || href.startsWith('#') || /^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith('/')) return whole;
    const [target] = href.split('#');
    const resolved = path.posix.normalize(path.posix.join(libraryDir, target)).replace(/\/+$/, '');
    const other = libraryDirs.get(resolved);
    if (other) return `href="${escapeHtml(apiUrl(other))}"`;
    const next = rewriteDocHref(href, {
      sourcePath: `${libraryDir}/README.md`,
      base: import.meta.env.BASE_URL,
      target: 'html',
      repoRoot: process.env.EBE_REPO_ROOT,
    });
    return next ? `href="${escapeHtml(next)}"` : whole;
  });
}

// --- Packages ---------------------------------------------------------------------------

/** Whether a package is a C library's bindings: every file with items in it is generated. */
export function isBindingsPackage(pkg: ApiPackage, summary?: ApiPackageSummary): boolean {
  if (summary?.generated) return true;
  const withItems = pkg.files.filter((file) => file.items.length > 0);
  return withItems.length > 0 && withItems.every((file) => file.generated);
}

/** Whether a package is its library's root, the package `use <library>;` imports. */
export function isLibraryRoot(pkg: { id: string; library: string }): boolean {
  return pkg.id === pkg.library;
}

/** `use core::http;`, or nothing for the root core package, which needs no import. */
export function importLine(summary: { id: string; name: string }): string | undefined {
  if (summary.id === 'core') return undefined;
  return `use ${summary.name};`;
}

/** The package path's parts with the packages they name: `core › http › ws`. */
export function packageCrumbs(pkgId: string): Array<{ name: string; id?: string }> {
  const data = loadApi();
  const parts = pkgId.split('/');
  return parts.map((name, i) => {
    const id = parts.slice(0, i + 1).join('/');
    return { name, id: data.packages.has(id) ? id : undefined };
  });
}

/** Documented share of a package: `100%`. */
export function coveragePercent(coverage: [number, number]): number {
  const [documented, total] = coverage;
  return total === 0 ? 100 : Math.floor((documented / total) * 100);
}

const COUNT_WORDS: Array<[ApiKind, string, string]> = [
  ['struct', 'struct', 'structs'],
  ['enum', 'enum', 'enums'],
  ['trait', 'trait', 'traits'],
  ['prim', 'primitive', 'primitives'],
  ['fn', 'function', 'functions'],
  ['const', 'constant', 'constants'],
  ['static', 'static', 'statics'],
  ['type', 'type alias', 'type aliases'],
];

/** `72 structs · 29 traits · 55 functions` */
export function countsText(counts: Partial<Record<ApiKind, number>>): string {
  return COUNT_WORDS.filter(([kind]) => counts[kind])
    .map(([kind, one, many]) => `${counts[kind]} ${counts[kind] === 1 ? one : many}`)
    .join(' · ');
}

const KIND_WORDS: Record<string, string> = {
  struct: 'struct',
  enum: 'enum',
  trait: 'trait',
  prim: 'primitive',
  fn: 'function',
  const: 'constant',
  static: 'static',
  type: 'type alias',
  package: 'package',
  example: 'example',
  catalog: 'API reference',
};

export function kindWord(kind: string): string {
  return KIND_WORDS[kind] ?? kind;
}

/** `os = "macos"` → `macOS only`: the systems an item is compiled for, in words. */
export function cfgText(cfg: string[] | undefined): string | undefined {
  if (!cfg || cfg.length === 0) return undefined;
  const names: Record<string, string> = {
    macos: 'macOS',
    linux: 'Linux',
    windows: 'Windows',
    unix: 'Unix',
    aarch64: 'ARM64',
    x86_64: 'x86-64',
    wasm32: 'WebAssembly',
  };
  return cfg
    .map((c) => {
      const m = /^\s*(\w+)\s*=\s*"([^"]*)"\s*$/.exec(c);
      return m ? (names[m[2]] ?? m[2]) : c;
    })
    .join(', ');
}

/** `linux-x86_64` → `Linux x86-64`: a target of the generator, in words. */
export function targetText(target: string): string {
  const [os, ...arch] = target.trim().split('-');
  const systems: Record<string, string> = { linux: 'Linux', macos: 'macOS', windows: 'Windows', wasm32: 'WebAssembly' };
  const arches: Record<string, string> = { x86_64: 'x86-64', aarch64: 'ARM64', wasm32: 'wasm32' };
  const archText = arch.join('-');
  return [systems[os] ?? os, arches[archText] ?? archText].filter(Boolean).join(' ');
}

/** The systems a merged item exists on, in words: `Linux x86-64, macOS ARM64`. */
export function platformsText(platforms: string[] | undefined): string | undefined {
  if (!platforms || platforms.length === 0) return undefined;
  return platforms.map(targetText).join(', ');
}
