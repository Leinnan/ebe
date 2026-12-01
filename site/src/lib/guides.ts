/**
 * The published guides as markdown, for the `.md` twins, llms.txt and llms-full.txt.
 */
import { getCollection, type CollectionEntry } from 'astro:content';
import { USER_DOCS, type DocEntryMeta } from '../docs.manifest';
import {
  buildAnchorIndex,
  markdownTwin,
  splitTitle,
  rewriteMarkdownLinks,
  type AnchorIndex,
  type LinkContext,
} from './doc-links';

export interface Guide {
  meta: DocEntryMeta;
  entry: CollectionEntry<'docs'>;
}

let guides: Promise<Guide[]> | undefined;

/** Every guide of the manifest with its source, in the manifest's order. */
export function loadGuides(): Promise<Guide[]> {
  guides ??= getCollection('docs').then((entries) => {
    const byId = new Map(entries.map((entry) => [entry.id, entry]));
    return USER_DOCS.map((meta) => {
      const entry = byId.get(meta.slug);
      if (!entry) throw new Error(`No source was loaded for ${meta.sourcePath} (${meta.slug}).`);
      return { meta, entry };
    });
  });
  return guides;
}

function anchorsOf(all: Guide[]): AnchorIndex {
  const bodies = new Map(all.map((guide) => [guide.meta.slug, guide.entry.body ?? '']));
  return buildAnchorIndex((doc) => bodies.get(doc.slug));
}

function markdownContext(meta: DocEntryMeta, anchors: AnchorIndex): LinkContext {
  return {
    sourcePath: meta.sourcePath,
    base: import.meta.env.BASE_URL,
    site: import.meta.env.SITE,
    target: 'markdown',
    anchors,
  };
}

/** The markdown twin of one guide. */
export async function twinOf(guide: Guide): Promise<string> {
  const anchors = anchorsOf(await loadGuides());
  return markdownTwin(guide.meta, guide.entry.body ?? '', markdownContext(guide.meta, anchors));
}

/**
 * One guide as a section of llms-full.txt: its title, the page it comes from, and its text
 * with links to the other guides' twins.
 */
export async function fullTextOf(guide: Guide, pageUrl: string): Promise<string> {
  const anchors = anchorsOf(await loadGuides());
  const { title, rest } = splitTitle(guide.entry.body ?? '');
  const body = rewriteMarkdownLinks(rest, markdownContext(guide.meta, anchors)).replace(/\s+$/, '');
  return `# ${title ?? guide.meta.title}\n\nSource: ${pageUrl}\n\n${body}\n`;
}

/** Drops the inline-code backticks of a manifest description, for plain-text uses. */
export function plainText(markdown: string): string {
  return markdown.replace(/`/g, '');
}
