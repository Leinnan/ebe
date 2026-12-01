/**
 * The one place that turns site paths into URLs. The base (`/ebe` on GitHub project pages,
 * `/` on a custom domain) and the origin come from `EBE_SITE_BASE` and `EBE_SITE_URL`
 * (see `src/lib/site-config.mjs`), so nothing else hard-codes them.
 */

/**
 * Joins a base such as `/ebe`, `/ebe/` or `/` with a site path such as `/docs/`.
 * Code that runs outside a page (the remark plugin) passes the base itself.
 */
export function joinBase(base: string, path: string): string {
  const cleanBase = base.endsWith('/') ? base.slice(0, -1) : base;
  if (!path || path === '/') {
    return `${cleanBase}/`;
  }
  const cleanPath = path.startsWith('/') ? path : `/${path}`;
  return `${cleanBase}${cleanPath}`;
}

/** Prefixes an internal path with Astro's configured base. */
export function withBase(path: string): string {
  return joinBase(import.meta.env.BASE_URL || '/', path);
}

/** Joins an origin such as `https://ebe.mevlyshkin.com` with a path that already has the base. */
export function joinOrigin(site: string, pathWithBase: string): string {
  return new URL(pathWithBase, site).toString();
}

/** The full URL of a site path, origin and base included: for llms.txt, JSON-LD and feeds. */
export function absoluteUrl(path: string): string {
  return joinOrigin(import.meta.env.SITE ?? 'https://ebe.mevlyshkin.com', withBase(path));
}

// Set by astro.config.mjs from src/lib/site-config.mjs: as constants in what Vite builds, in
// the environment for what loads this file outside it (the remark plugin). Scripts that node
// runs alone, such as tests, get the fallbacks.
declare const __EBE_REPO_URL__: string | undefined;
declare const __EBE_REPO_BRANCH__: string | undefined;
const fromEnv = (name: string): string | undefined =>
  typeof process === 'undefined' ? undefined : process.env[name] || undefined;

/** The repository of the site's sources: the one the site is built from. */
export const REPO_URL: string =
  (typeof __EBE_REPO_URL__ === 'string' && __EBE_REPO_URL__) || fromEnv('EBE_REPO_URL') || 'https://github.com/Leinnan/ebe';
const REPO_BRANCH: string =
  (typeof __EBE_REPO_BRANCH__ === 'string' && __EBE_REPO_BRANCH__) || fromEnv('EBE_REPO_BRANCH') || 'main';
export const GITHUB_BLOB_BASE = `${REPO_URL}/blob/${REPO_BRANCH}`;
export const GITHUB_TREE_BASE = `${REPO_URL}/tree/${REPO_BRANCH}`;
