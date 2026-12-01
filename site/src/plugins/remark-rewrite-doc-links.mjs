import { readFileSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { visit } from 'unist-util-visit';
import { buildAnchorIndex, rewriteDocHref } from '../lib/doc-links.ts';

/**
 * Transforms the repository's markdown guides for the website without requiring frontmatter
 * or GitHub-breaking edits in the sources:
 * 1. Strips the leading H1 heading (DocsLayout renders the title in its page header).
 * 2. Rewrites relative links: to the page of a published guide (`docs.manifest.ts`), to the
 *    chapter that now holds a section of a moved file, or to the file on GitHub.
 *
 * @param {{ base: string, repoRoot: string }} options
 */
export function remarkDocTransform(options) {
  const { base, repoRoot } = options;

  return (tree, file) => {
    if (
      Array.isArray(tree.children) &&
      tree.children.length > 0 &&
      tree.children[0].type === 'heading' &&
      tree.children[0].depth === 1
    ) {
      tree.children.shift();
    }

    const filePath = typeof file?.path === 'string' ? file.path : undefined;
    if (!filePath) return;
    const sourcePath = relative(repoRoot, filePath).split(sep).join('/');
    if (sourcePath.startsWith('../')) return;

    // Read here rather than once, so that `astro dev` sees chapters gain headings.
    const anchors = buildAnchorIndex((doc) => {
      try {
        return readFileSync(join(repoRoot, doc.sourcePath), 'utf8');
      } catch {
        return undefined;
      }
    });
    const context = { sourcePath, base, target: 'html', anchors, repoRoot };

    visit(tree, (node) => {
      if ((node.type === 'link' || node.type === 'definition') && typeof node.url === 'string') {
        const next = rewriteDocHref(node.url, context);
        if (next !== undefined) node.url = next;
      }
    });
  };
}
