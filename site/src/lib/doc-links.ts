/**
 * How a link in a guide's markdown source becomes a link on the site. The guides are plain
 * repository files that read well on GitHub, so they link each other relatively
 * (`ownership.md#moves`, `../packages-and-native.md`) and link the rest of the repository
 * (`../core/`, `../benchmarks/README.md`).
 *
 * One function, `rewriteDocHref`, decides where each such link goes, for the two ways a guide
 * is published: as an HTML page (the remark plugin) and as a markdown twin (the `.md`
 * endpoints, llms-full.txt). Published guides link each other; everything else goes to GitHub.
 *
 * Imports carry their `.ts` extension because `astro.config.mjs` loads this file through the
 * remark plugin before Vite is involved.
 */
import { statSync } from 'node:fs';
import { join, posix } from 'node:path';
import {
  MOVED_SOURCES,
  docMarkdownPath,
  docPath,
  getChildDocs,
  getParentSlugs,
  getDocBySourcePath,
  type DocEntryMeta,
} from '../docs.manifest.ts';
import { GITHUB_BLOB_BASE, GITHUB_TREE_BASE, REPO_URL, joinBase, joinOrigin } from './url.ts';

export interface SourceHeading {
  depth: number;
  text: string;
  slug: string;
}

/** Where a heading of a moved page lives now: the chapter, and whether it is its title. */
export interface AnchorHome {
  slug: string;
  title: boolean;
}

/** For each page that took over a moved file's sections: anchor → the chapter that holds it. */
export type AnchorIndex = Map<string, Map<string, AnchorHome>>;

export interface LinkContext {
  /** The file the link is written in, relative to the repository root. */
  sourcePath: string;
  /** The site's base, `/ebe` or `/`. */
  base: string;
  /** `html` links pages (`/ebe/docs/x/`); `markdown` links twins with full URLs. */
  target: 'html' | 'markdown';
  /** The site's origin; markdown links are absolute so they work outside the site. */
  site?: string;
  /** Where the sections of moved files went (see `MOVED_SOURCES`). */
  anchors?: AnchorIndex;
  /** The repository on disk, to tell a link to a directory from a link to a file. */
  repoRoot?: string;
}

const FENCE = /^(\s*)(`{3,}|~{3,})(.*)$/;

/**
 * The anchor GitHub and Astro give a heading: github-slugger's rules, for heading text with
 * its inline markup removed. Checked against Astro's own anchors when the language index is
 * built.
 */
export function headingSlug(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}\p{Pc}\- ]/gu, '')
    .replace(/ /g, '-');
}

function headingText(raw: string): string {
  return raw
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[`*]/g, '')
    .trim();
}

/** The ATX headings of a markdown source, outside code blocks, with their anchors. */
export function markdownHeadings(source: string): SourceHeading[] {
  const headings: SourceHeading[] = [];
  const seen = new Map<string, number>();
  let fence: string | undefined;
  for (const line of source.split('\n')) {
    const f = FENCE.exec(line);
    if (fence === undefined) {
      if (f) {
        fence = f[2];
        continue;
      }
    } else {
      if (f && f[2][0] === fence[0] && f[2].length >= fence.length && f[3].trim() === '') {
        fence = undefined;
      }
      continue;
    }
    const h = /^ {0,3}(#{1,6})[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$/.exec(line);
    if (!h) continue;
    const text = headingText(h[2]);
    let slug = headingSlug(text);
    const count = seen.get(slug);
    if (count !== undefined) {
      seen.set(slug, count + 1);
      slug = `${slug}-${count + 1}`;
    }
    seen.set(slug, seen.get(slug) ?? 0);
    headings.push({ depth: h[1].length, text, slug });
  }
  return headings;
}

/**
 * Collects, for every page that has pages under it (and every page in `MOVED_SOURCES`), the
 * anchors of those pages. A section that moved from the parent to one of its pages keeps
 * working links. `readSource` gives a page's markdown, from disk or from the content collection.
 */
export function buildAnchorIndex(readSource: (doc: DocEntryMeta) => string | undefined): AnchorIndex {
  const index: AnchorIndex = new Map();
  for (const parent of new Set([...getParentSlugs(), ...Object.values(MOVED_SOURCES)])) {
    const anchors = new Map<string, AnchorHome>();
    for (const chapter of getChildDocs(parent)) {
      const source = readSource(chapter);
      if (source === undefined) continue;
      markdownHeadings(source).forEach((heading, i) => {
        if (!anchors.has(heading.slug)) {
          anchors.set(heading.slug, { slug: chapter.slug, title: i === 0 && heading.depth === 1 });
        }
      });
    }
    index.set(parent, anchors);
  }
  return index;
}

/** The page and fragment a section of a moved file is found at now. */
export function movedSectionTarget(
  parent: string,
  anchor: string,
  anchors: AnchorIndex | undefined,
): { slug: string; fragment: string } {
  const home = anchor ? anchors?.get(parent)?.get(anchor) : undefined;
  if (!home) return { slug: parent, fragment: anchor ? `#${anchor}` : '' };
  return { slug: home.slug, fragment: home.title ? '' : `#${anchor}` };
}

function pageHref(slug: string, fragment: string, ctx: LinkContext): string {
  if (ctx.target === 'html') return joinBase(ctx.base, docPath(slug)) + fragment;
  return joinOrigin(requireSite(ctx), joinBase(ctx.base, docMarkdownPath(slug))) + fragment;
}

function requireSite(ctx: LinkContext): string {
  if (!ctx.site) throw new Error('Markdown links are absolute: pass the site origin.');
  return ctx.site;
}

function isDirectory(repoRoot: string | undefined, repoPath: string): boolean {
  if (!repoRoot) return false;
  try {
    return statSync(join(repoRoot, repoPath)).isDirectory();
  } catch {
    return false;
  }
}

/**
 * Where a link written in a guide goes on the site, or `undefined` to leave it as written
 * (absolute URLs, same-page anchors, and paths that leave the repository). A site path such
 * as `/api/core/fs/` gets the site's base, and the origin in markdown.
 */
export function rewriteDocHref(href: string, ctx: LinkContext): string | undefined {
  if (!href || href.startsWith('#') || href.startsWith('//') || /^[a-z][a-z0-9+.-]*:/i.test(href)) {
    return undefined;
  }
  if (href.startsWith('/')) {
    const onSite = joinBase(ctx.base, href);
    return ctx.target === 'html' ? onSite : joinOrigin(requireSite(ctx), onSite);
  }
  const parts = /^([^?#]*)(\?[^#]*)?(#.*)?$/.exec(href);
  if (!parts) return undefined;
  const [, rawPath, query = '', fragment = ''] = parts;
  if (!rawPath) return undefined;

  let decoded = rawPath;
  try {
    decoded = decodeURI(rawPath);
  } catch {
    // Keep the path as written.
  }
  const resolved = posix.join(posix.dirname(ctx.sourcePath), decoded);
  if (resolved === '..' || resolved.startsWith('../')) return undefined;
  const linksDirectory = resolved.endsWith('/');
  const repoPath = resolved.replace(/\/+$/, '').replace(/^\.$/, '');

  const doc = getDocBySourcePath(repoPath) ?? getDocBySourcePath(`${repoPath}/README.md`);
  if (doc) return pageHref(doc.slug, fragment, ctx);

  const movedTo = MOVED_SOURCES[repoPath];
  if (movedTo) {
    const target = movedSectionTarget(movedTo, fragment.slice(1), ctx.anchors);
    return pageHref(target.slug, target.fragment, ctx);
  }

  if (repoPath === 'README.md') {
    const home = joinBase(ctx.base, '/');
    return (ctx.target === 'html' ? home : joinOrigin(requireSite(ctx), home)) + fragment;
  }

  if (!repoPath) return `${REPO_URL}${fragment}`;
  const encoded = encodeURI(repoPath);
  const directory = linksDirectory || isDirectory(ctx.repoRoot, repoPath);
  return `${directory ? GITHUB_TREE_BASE : GITHUB_BLOB_BASE}/${encoded}${query}${fragment}`;
}

/** Blanks fenced code blocks and inline code spans, keeping every offset where it was. */
function maskCode(source: string): string {
  const out = source.split('');
  let pos = 0;
  let fence: string | undefined;
  for (const line of source.split('\n')) {
    const f = FENCE.exec(line);
    let code = false;
    if (fence === undefined) {
      if (f) {
        fence = f[2];
        code = true;
      }
    } else {
      code = true;
      if (f && f[2][0] === fence[0] && f[2].length >= fence.length && f[3].trim() === '') {
        fence = undefined;
      }
    }
    if (code) out.fill(' ', pos, pos + line.length);
    pos += line.length + 1;
  }
  const text = out.join('');
  for (let i = 0; i < text.length; ) {
    if (text[i] !== '`') {
      i += 1;
      continue;
    }
    let j = i;
    while (text[j] === '`') j += 1;
    const run = text.slice(i, j);
    const close = new RegExp(`(?<!\`)${run}(?!\`)`, 'g');
    close.lastIndex = j;
    const end = close.exec(text);
    if (!end) {
      i = j;
      continue;
    }
    for (let k = i; k < end.index + run.length; k += 1) {
      if (out[k] !== '\n') out[k] = ' ';
    }
    i = end.index + run.length;
  }
  return out.join('');
}

/**
 * Rewrites the destinations of inline links (`[text](dest)`) and link definitions
 * (`[label]: dest`) in a markdown source, leaving code and everything else as written.
 */
export function rewriteMarkdownLinks(source: string, ctx: LinkContext): string {
  const masked = maskCode(source);
  const edits: Array<{ start: number; end: number; text: string }> = [];
  const patterns = [
    /\]\(\s*(<[^>\n]*>|[^\s()<>]+)/g,
    /^ {0,3}\[[^\]\n]+\]:[ \t]*(<[^>\n]*>|\S+)/gm,
  ];
  for (const pattern of patterns) {
    for (const match of masked.matchAll(pattern)) {
      const dest = match[1];
      const start = (match.index ?? 0) + match[0].length - dest.length;
      const angled = dest.startsWith('<');
      const href = angled ? dest.slice(1, -1) : dest;
      const next = rewriteDocHref(href, ctx);
      if (next !== undefined) {
        edits.push({ start, end: start + dest.length, text: angled ? `<${next}>` : next });
      }
    }
  }
  edits.sort((a, b) => b.start - a.start);
  let out = source;
  for (const edit of edits) out = out.slice(0, edit.start) + edit.text + out.slice(edit.end);
  return out;
}

/** The source's leading H1 and what follows it, or no title when it does not start with one. */
export function splitTitle(source: string): { title?: string; rest: string } {
  const trimmed = source.replace(/^﻿/, '').replace(/^\s*\n/, '');
  const h1 = /^# +(.+?)\s*#*\s*(?:\n|$)/.exec(trimmed);
  if (!h1) return { rest: trimmed };
  return { title: h1[1], rest: trimmed.slice(h1[0].length).replace(/^\s*\n/, '') };
}

/** A guide as its markdown twin: its own H1 (or the manifest's title) and site links. */
export function markdownTwin(doc: DocEntryMeta, source: string, ctx: LinkContext): string {
  const { title, rest } = splitTitle(source);
  const body = rewriteMarkdownLinks(rest, ctx).replace(/\s+$/, '');
  return `# ${title ?? doc.title}\n\n${body}\n`;
}
