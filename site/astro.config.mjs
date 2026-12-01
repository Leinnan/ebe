import { fileURLToPath } from 'node:url';
import { defineConfig } from 'astro/config';
import sitemap from '@astrojs/sitemap';
import { remarkDocTransform } from './src/plugins/remark-rewrite-doc-links.mjs';
import { REPO_BRANCH, REPO_URL, SITE_BASE, SITE_URL } from './src/lib/site-config.mjs';
import { resolveApiDataDir } from './src/lib/api-data-dir.mjs';
import apiFiles from './src/integrations/api-files.mjs';
import { ebeLanguage } from './src/lib/ebe-language.ts';

// The guides are repository files (docs/, CHANGELOG.md), read from the repository root.
const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const siteDir = fileURLToPath(new URL('.', import.meta.url));

// The API reference's data: site/.api after `npm run api`, else the committed fixture
// (src/lib/api-data-dir.mjs). Pages read it through src/lib/api.ts, which finds it here.
const api = resolveApiDataDir(siteDir);
process.env.EBE_API_DIR = api.dir;
process.env.EBE_REPO_ROOT = repoRoot;
// for what loads src/lib/url.ts outside Vite, such as the remark plugin
process.env.EBE_REPO_URL = REPO_URL;
process.env.EBE_REPO_BRANCH = REPO_BRANCH;
if (!process.env.EBE_API_SOURCE_LOGGED) {
  process.env.EBE_API_SOURCE_LOGGED = '1';
  console.log(`[api] API reference from ${api.source}`);
}

/**
 * `astro dev` matches the dynamic `docs/[...slug].md.ts` endpoint only with the trailing
 * slash `trailingSlash: 'always'` asks of dynamic routes, although the build writes plain
 * `docs/<slug>.md` files. Give dev requests for a twin that slash, so twins and the
 * "Copy page as Markdown" button work there too.
 */
function markdownTwinsInDev() {
  const twin = new RegExp(`^${SITE_BASE.replace(/\/$/, '')}/docs/.+\\.md$`);
  return {
    name: 'ebe-markdown-twins-in-dev',
    configureServer(server) {
      // Astro puts its trailing-slash check first in a post hook; this one, later, goes before it.
      return () => {
        server.middlewares.stack.unshift({
          route: '',
          handle: (req, _res, next) => {
            const [pathname, query] = (req.url ?? '').split('?');
            if (twin.test(pathname)) req.url = `${pathname}/${query === undefined ? '' : `?${query}`}`;
            next();
          },
        });
      };
    },
  };
}

export default defineConfig({
  // EBE_SITE_URL and EBE_SITE_BASE (src/lib/site-config.mjs) say where the site is served.
  site: SITE_URL,
  base: SITE_BASE,
  trailingSlash: 'always',
  integrations: [sitemap(), apiFiles({ apiDir: api.dir, repoRoot, base: SITE_BASE })],
  markdown: {
    shikiConfig: {
      themes: {
        dark: 'github-dark-default',
        light: 'github-light-default',
      },
      defaultColor: false,
      wrap: false,
      langs: [ebeLanguage],
    },
    remarkPlugins: [[remarkDocTransform, { base: SITE_BASE, repoRoot }]],
  },
  vite: {
    // the repository "view source" links point into (src/lib/url.ts)
    define: {
      __EBE_REPO_URL__: JSON.stringify(REPO_URL),
      __EBE_REPO_BRANCH__: JSON.stringify(REPO_BRANCH),
    },
    plugins: [markdownTwinsInDev()],
  },
});
