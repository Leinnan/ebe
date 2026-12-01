/**
 * The markdown twin of every guide, at the page's URL without its trailing slash plus `.md`
 * (`/docs/language/ownership/` → `/docs/language/ownership.md`), as llms.txt describes.
 */
import type { APIRoute, GetStaticPaths } from 'astro';
import { loadGuides, twinOf, type Guide } from '../../lib/guides';

export const getStaticPaths = (async () => {
  const guides = await loadGuides();
  return guides.map((guide) => ({ params: { slug: guide.meta.slug }, props: { guide } }));
}) satisfies GetStaticPaths;

export const GET: APIRoute<{ guide: Guide }> = async ({ props }) => {
  return new Response(await twinOf(props.guide), {
    headers: { 'Content-Type': 'text/markdown; charset=utf-8' },
  });
};
