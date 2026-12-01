/**
 * Where the site is published, read once from the environment so that moving it is one
 * setting and not an edit:
 *
 * - `EBE_SITE_URL`: the origin, without a path (default `https://ebe.mevlyshkin.com`, the
 *   custom domain of the site's GitHub Pages).
 * - `EBE_SITE_BASE`: the path the site lives under (default `/`). At `/` the site also has the
 *   files that only make sense at the root of a domain, such as robots.txt and .well-known/;
 *   a GitHub project page without a domain of its own would be `/ebe`.
 *
 * `astro.config.mjs` passes both to Astro; pages read them back as `import.meta.env.SITE`
 * and `import.meta.env.BASE_URL` through `src/lib/url.ts`.
 */

import { execSync } from 'node:child_process';

/** @param {string | undefined} value */
function normalizeSite(value) {
  const raw = (value ?? '').trim() || 'https://ebe.mevlyshkin.com';
  const url = new URL(raw);
  if (url.pathname !== '/' || url.search || url.hash) {
    throw new Error(
      `EBE_SITE_URL must be an origin such as https://example.org, without a path (got ${raw}); put the path in EBE_SITE_BASE.`,
    );
  }
  return url.origin;
}

/**
 * `/ebe`, `ebe/` and `/ebe/` all mean `/ebe`; an empty value means `/`.
 * @param {string | undefined} value
 */
function normalizeBase(value) {
  const raw = (value ?? '/').trim();
  const trimmed = raw.replace(/^\/+|\/+$/g, '');
  return trimmed ? `/${trimmed}` : '/';
}

/**
 * The repository the site's sources are in, for "view source" and "edit" links: `EBE_REPO_URL`,
 * else the repository GitHub Actions builds (`GITHUB_REPOSITORY`), else git's `origin` on
 * GitHub, else the repository at the time of writing. Following the build keeps the links
 * right when the repository moves.
 */
function readRepoUrl() {
  const explicit = process.env.EBE_REPO_URL?.trim();
  if (explicit) return explicit.replace(/\/+$/, '');
  const repository = process.env.GITHUB_REPOSITORY?.trim();
  if (repository) return `${(process.env.GITHUB_SERVER_URL || 'https://github.com').replace(/\/+$/, '')}/${repository}`;
  try {
    const origin = execSync('git remote get-url origin', { stdio: ['ignore', 'pipe', 'ignore'] }).toString().trim();
    const match = origin.match(/github\.com[:/]([^/\s]+\/[^/\s]+?)(?:\.git)?\/?$/);
    if (match) return `https://github.com/${match[1]}`;
  } catch {
    // Not a git checkout, or no git.
  }
  return 'https://github.com/Leinnan/ebe';
}

export const SITE_URL = normalizeSite(process.env.EBE_SITE_URL);
export const REPO_URL = readRepoUrl();
/** The branch the links name (`EBE_REPO_BRANCH`, default `main`), the one the site is deployed from. */
export const REPO_BRANCH = process.env.EBE_REPO_BRANCH?.trim() || 'main';
export const SITE_BASE = normalizeBase(process.env.EBE_SITE_BASE);
/** True when the site is served from the root of its domain. */
export const AT_DOMAIN_ROOT = SITE_BASE === '/';
