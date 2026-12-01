/**
 * llms-full.txt: every guide of llms.txt's "Guides" section, in reading order, each with its
 * title and the page it comes from. Links point at the guides' markdown twins.
 */
import type { APIRoute } from 'astro';
import { docPath } from '../docs.manifest';
import { fullTextOf, loadGuides } from '../lib/guides';
import { absoluteUrl } from '../lib/url';

export const GET: APIRoute = async () => {
  const guides = (await loadGuides()).filter((guide) => guide.meta.llms === 'guide');
  const sections = await Promise.all(
    guides.map((guide) => fullTextOf(guide, absoluteUrl(docPath(guide.meta.slug)))),
  );
  return new Response(sections.join('\n'), { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
