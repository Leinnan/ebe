/**
 * Files that only mean something at the root of a domain. They are written only when the
 * site is served from `/` (EBE_SITE_BASE=/); under a path such as `/ebe/` nobody reads them.
 */
import type { APIRoute, GetStaticPaths } from 'astro';
import { absoluteUrl } from '../lib/url';

const FILES: Record<string, () => string> = {
  robots: () =>
    [
      '# Content-Signal (the Content Signals Policy) says what crawlers may use these pages for:',
      '# search=yes to index them, ai-input=yes to use them as input to AI answers, ai-train=yes',
      '# to train models on them. For a new language, models learning it from its docs is the point.',
      'User-agent: *',
      'Content-Signal: search=yes, ai-input=yes, ai-train=yes',
      'Allow: /',
      '',
      `Sitemap: ${absoluteUrl('/sitemap-index.xml')}`,
      '',
    ].join('\n'),
};

export const getStaticPaths = (() => {
  const atRoot = import.meta.env.BASE_URL === '/';
  return atRoot ? Object.keys(FILES).map((rootFile) => ({ params: { rootFile } })) : [];
}) satisfies GetStaticPaths;

export const GET: APIRoute = ({ params }) => {
  const file = FILES[params.rootFile ?? ''];
  if (!file) return new Response(null, { status: 404 });
  return new Response(file(), { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
