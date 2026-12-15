/**
 * /api/llms.txt (https://llmstxt.org): every package of the API reference with its summary
 * and its markdown, grouped by library and category, for a model to fetch what it needs.
 */
import type { APIRoute } from 'astro';
import { apiMarkdownPath, importLine, loadApi } from '../../lib/api';
import { loadCatalog } from '../../lib/api-catalog';
import { absoluteUrl } from '../../lib/url';

export const GET: APIRoute = () => {
  const data = loadApi();
  const { groups } = loadCatalog();
  const lines = [
    '# Ebe API reference',
    '',
    `> The packages of Ebe's core library and of the libraries vendored with the compiler (raylib, SDL3, Dear ImGui, libui, Raven and others), as markdown: one file per package and one per type, trait or primitive type. Documented for ${data.manifest.target}.`,
    '',
    `A package's file lists its types and documents its functions and constants. A type's file has its fields, variants, methods and trait implementations. In a project, \`ebe doc show <name>\` prints the same for the installed compiler and dependencies (\`ebe doc show core::Vec::push\`), and \`ebe doc --format markdown\` writes all of it to .ebe/doc-md/.`,
    '',
    `- [All packages](${absoluteUrl('/api.md')}): the catalog, by category.`,
    `- [Machine-readable data](${absoluteUrl('/api/data/manifest.json')}): the JSON this reference is made from (manifest.json, pkg/<package>.json, symbols.json).`,
    '',
  ];
  for (const group of groups) {
    for (const { category, entries } of group.categories) {
      lines.push(`## ${group.title}: ${category}`, '');
      for (const entry of entries) {
        const imports = importLine(entry.summary);
        const lead = [imports ? `\`${imports}\`` : undefined, entry.version ? `v${entry.version}` : undefined]
          .filter(Boolean)
          .join(', ');
        const summary = entry.summary.summary ?? data.libraries.get(entry.summary.library)?.description ?? '';
        lines.push(`- [${entry.summary.name}](${absoluteUrl(apiMarkdownPath(entry.id))}): ${lead ? `${lead}. ` : ''}${summary}`);
      }
      lines.push('');
    }
  }
  return new Response(lines.join('\n'), { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
