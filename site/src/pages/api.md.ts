/**
 * /api.md: the catalog as markdown, the twin of /api/. Links are relative, like those of the
 * packages' own twins next to it (`api/core.md`).
 */
import type { APIRoute } from 'astro';
import { countsText, coveragePercent, importLine, loadApi } from '../lib/api';
import { loadCatalog } from '../lib/api-catalog';

export const GET: APIRoute = () => {
  const data = loadApi();
  const { groups, entries } = loadCatalog();
  const lines = [
    '# API reference',
    '',
    `Every package of Ebe's core library and of its vendored libraries, ${entries.size} in all, written from their doc comments by \`ebe doc\`. Documented for \`${data.manifest.target}\`. Each package and each type has its own page. A page's Markdown is at its URL without the trailing slash, followed by \`.md\`.`,
    '',
  ];
  for (const group of groups) {
    lines.push(`## ${group.title}`, '');
    for (const { category, entries: list } of group.categories) {
      lines.push(`### ${category}`, '');
      for (const entry of list) {
        const imports = importLine(entry.summary);
        const facts = [
          imports ? `\`${imports}\`` : undefined,
          entry.version ? `version ${entry.version}` : undefined,
          countsText(entry.summary.counts),
          `${coveragePercent(entry.summary.coverage)}% documented`,
          entry.bindings ? 'generated C bindings' : undefined,
          entry.summary.platform_specific ? 'platform-specific' : undefined,
        ].filter(Boolean);
        lines.push(`- [\`${entry.summary.name}\`](api/${entry.id}.md): ${entry.summary.summary ?? ''} (${facts.join('; ')})`);
      }
      lines.push('');
    }
  }
  return new Response(lines.join('\n'), { headers: { 'Content-Type': 'text/markdown; charset=utf-8' } });
};
