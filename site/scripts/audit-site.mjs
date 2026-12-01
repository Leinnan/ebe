#!/usr/bin/env node
/**
 * Automated build-time privacy, security, LFS, link and agent-file audit.
 * Fails CI if the static site under `site/dist/` leaks any third-party asset requests (the
 * one exception is the GoatCounter page-view script, ALLOWED_EXTERNAL_SCRIPT below),
 * has broken internal routes, unrewritten `.md` links, Git LFS pointers, pages over the size
 * budget, or llms.txt / llms-full.txt / markdown twins / robots.txt that do not hold up.
 *
 * The site's origin and base are read from the build itself (the home page's canonical URL),
 * so the audit checks whatever EBE_SITE_URL and EBE_SITE_BASE the build was made with.
 */
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const DIST_DIR = path.resolve(import.meta.dirname, '../dist');
const WARN_HTML_BYTES = 500 * 1024;
const MAX_HTML_BYTES = 2 * 1024 * 1024;

if (!fs.existsSync(DIST_DIR)) {
  console.error(`Missing build output at ${DIST_DIR}. Run \`npm run build\` first.`);
  process.exit(1);
}

const errors = [];
const warnings = [];

function walk(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walk(full));
    else out.push(full);
  }
  return out;
}

/** The origin and base the site was built for, from the home page's canonical URL. */
function detectSite() {
  const home = path.join(DIST_DIR, 'index.html');
  const html = fs.existsSync(home) ? fs.readFileSync(home, 'utf8') : '';
  for (const tag of html.match(/<link\b[^>]*>/gi) ?? []) {
    if (/\brel=["']canonical["']/i.test(tag)) {
      const href = /\bhref=["']([^"']+)["']/i.exec(tag)?.[1];
      if (href) {
        const url = new URL(href);
        return { origin: url.origin, base: url.pathname.replace(/\/+$/, '') };
      }
    }
  }
  console.error('Cannot tell the site’s base: dist/index.html has no canonical link.');
  process.exit(1);
}

const { origin: SITE_ORIGIN, base: BASE_PREFIX } = detectSite();
/** Every page URL starts with this: `/ebe/`, or `/` at the root of a domain. */
const BASE_ROOT = `${BASE_PREFIX}/`;
const SITE_ROOT_URL = `${SITE_ORIGIN}${BASE_ROOT}`;

/** The dist file a site path (under the base, without fragment) is served from, if any. */
function distFileFor(sitePath) {
  if (!sitePath.startsWith(BASE_ROOT) && sitePath !== BASE_PREFIX) return undefined;
  let sub = sitePath.slice(BASE_PREFIX.length) || '/';
  try {
    sub = decodeURIComponent(sub);
  } catch {
    // Keep it as written.
  }
  const candidates = sub.endsWith('/')
    ? [path.join(DIST_DIR, sub, 'index.html')]
    : [path.join(DIST_DIR, sub), path.join(DIST_DIR, sub, 'index.html')];
  return candidates.find((c) => fs.existsSync(c) && fs.statSync(c).isFile());
}

/** The URL path a dist HTML file is served at. */
function pagePathOf(htmlFile) {
  const rel = path.relative(DIST_DIR, htmlFile).split(path.sep).join('/');
  if (rel === 'index.html') return BASE_ROOT;
  if (rel.endsWith('/index.html')) return `${BASE_ROOT}${rel.slice(0, -'index.html'.length)}`;
  return `${BASE_ROOT}${rel}`;
}

function attr(tag, name) {
  return new RegExp(`\\b${name}=["']([^"']*)["']`, 'i').exec(tag)?.[1];
}

const files = walk(DIST_DIR);
const htmlFiles = files.filter((f) => f.endsWith('.html'));
const cssFiles = files.filter((f) => f.endsWith('.css'));
const imageFiles = files.filter((f) => /\.(png|jpe?g|webp|avif|gif|ico)$/i.test(f));
const markdownFiles = files.filter((f) => f.endsWith('.md'));
const advertisedTwins = new Set();

// 1. Ensure no built raster asset is a Git LFS pointer file.
for (const img of imageFiles) {
  const head = fs.readFileSync(img, 'utf8').slice(0, 64);
  if (head.startsWith('version https://git-lfs.github.com/spec/')) {
    errors.push(`Git LFS pointer leaked into dist: ${path.relative(DIST_DIR, img)}`);
  }
}

// 2. Check HTML files for zero third-party asset loads, CSP, size, structured data, markdown
//    twins and valid internal links.
const FORBIDDEN_EXTERNAL_ATTR =
  /<(script|img|iframe|video|audio|source|embed|object)\b[^>]*\bsrc=["'](https?:)?\/\//gi;
const FORBIDDEN_EXTERNAL_LINK =
  /<link\b[^>]*rel=["'](?:stylesheet|preload|preconnect|dns-prefetch|modulepreload)["'][^>]*href=["'](https?:)?\/\//gi;
// The GoatCounter analytics tag in BaseLayout.astro: the only external load the site makes.
const ALLOWED_EXTERNAL_SCRIPT =
  /<script\b(?=[^>]*\bdata-goatcounter=["']https:\/\/ebe-mevlyshkin\.goatcounter\.com\/count["'])[^>]*\bsrc=["']\/\/gc\.zgo\.at\/count\.js["'][^>]*>/gi;
const FORBIDDEN_TRACKERS =
  /(google-analytics\.com|googletagmanager\.com|fonts\.googleapis\.com|fonts\.gstatic\.com|plausible\.io|cdn\.jsdelivr\.net|unpkg\.com|cdnjs\.cloudflare\.com)/i;

for (const htmlFile of htmlFiles) {
  const rel = path.relative(DIST_DIR, htmlFile);
  const content = fs.readFileSync(htmlFile, 'utf8');

  const size = Buffer.byteLength(content);
  if (size > MAX_HTML_BYTES) {
    errors.push(`${rel} is ${(size / 1024).toFixed(0)} KB, over the ${MAX_HTML_BYTES / 1024} KB limit for a page`);
  } else if (size > WARN_HTML_BYTES) {
    warnings.push(`${rel} is ${(size / 1024).toFixed(0)} KB, over the ${WARN_HTML_BYTES / 1024} KB budget for a page`);
  }

  if (content.includes('href="ebe:')) {
    errors.push(`An ebe: link was not rewritten in ${rel}`);
  }

  if (!content.includes('Content-Security-Policy')) {
    errors.push(`Missing Content-Security-Policy meta tag in ${rel}`);
  }

  for (const match of content.replace(ALLOWED_EXTERNAL_SCRIPT, '').matchAll(FORBIDDEN_EXTERNAL_ATTR)) {
    errors.push(`External asset tag in ${rel}: ${match[0]}`);
  }

  for (const match of content.matchAll(FORBIDDEN_EXTERNAL_LINK)) {
    errors.push(`External stylesheet/preconnect in ${rel}: ${match[0]}`);
  }

  if (FORBIDDEN_TRACKERS.test(content)) {
    const m = content.match(FORBIDDEN_TRACKERS);
    errors.push(`Forbidden third-party host referenced in ${rel}: ${m?.[0]}`);
  }

  // JSON-LD blocks have to be valid JSON with a schema.org context.
  for (const match of content.matchAll(
    /<script\b[^>]*type=["']application\/ld\+json["'][^>]*>([\s\S]*?)<\/script>/gi,
  )) {
    try {
      const data = JSON.parse(match[1]);
      if (data?.['@context'] !== 'https://schema.org') {
        errors.push(`JSON-LD without the schema.org context in ${rel}`);
      }
    } catch (error) {
      errors.push(`Invalid JSON-LD in ${rel}: ${error.message}`);
    }
  }

  // Script bodies are code and data, not links; markdown alternates are checked on their own.
  let linkable = content.replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, '');
  for (const tag of linkable.match(/<link\b[^>]*>/gi) ?? []) {
    if (attr(tag, 'rel') !== 'alternate' || attr(tag, 'type') !== 'text/markdown') continue;
    const href = attr(tag, 'href') ?? '';
    advertisedTwins.add(href);
    if (!href.endsWith('.md') || !distFileFor(href.split('#')[0])) {
      errors.push(`Markdown twin advertised by ${rel} does not exist: ${href}`);
    }
    linkable = linkable.replace(tag, '');
  }

  const pagePath = pagePathOf(htmlFile);
  for (const match of linkable.matchAll(/\bhref=["']([^"']+)["']/gi)) {
    const href = match[1].replace(/&amp;/g, '&');
    if (
      href.startsWith('http://') ||
      href.startsWith('https://') ||
      href.startsWith('mailto:') ||
      href.startsWith('#') ||
      href.startsWith('data:')
    ) {
      continue;
    }

    const [pathOnly] = href.split(/[?#]/);
    if (!pathOnly) continue;

    if (pathOnly.endsWith('.md')) {
      errors.push(`Unrewritten relative .md link in ${rel}: ${href}`);
      continue;
    }

    const sitePath = new URL(pathOnly, `https://audit.invalid${pagePath}`).pathname;
    if (!sitePath.startsWith(BASE_ROOT)) {
      errors.push(`Internal link outside the site's base (${BASE_ROOT}) in ${rel}: ${href}`);
      continue;
    }
    if (!distFileFor(sitePath)) {
      errors.push(`Broken internal link in ${rel}: ${href}`);
    }
  }
}

// 3. Check CSS files for external @import or remote url(...).
for (const cssFile of cssFiles) {
  const rel = path.relative(DIST_DIR, cssFile);
  const content = fs.readFileSync(cssFile, 'utf8');
  if (/url\(\s*["']?(https?:)?\/\//i.test(content) || /@import\s+["']?(https?:)?\/\//i.test(content)) {
    errors.push(`External CSS resource referenced in ${rel}`);
  }
}

// 4. Confirm offline Pagefind search bundle exists.
if (!fs.existsSync(path.join(DIST_DIR, 'pagefind/pagefind.js'))) {
  errors.push('Missing offline search index at dist/pagefind/pagefind.js');
}

// 5. llms.txt and llms-full.txt: llms.txt's structure, and every link to this site resolves.
/** The text outside code blocks and inline code, where links are links and not examples. */
function proseOf(markdown) {
  let fence;
  const lines = [];
  for (const line of markdown.split('\n')) {
    const f = /^\s*(`{3,}|~{3,})(.*)$/.exec(line);
    if (fence === undefined) {
      if (f) {
        fence = f[1];
        continue;
      }
      lines.push(line);
    } else if (f && f[1][0] === fence[0] && f[1].length >= fence.length && f[2].trim() === '') {
      fence = undefined;
    }
  }
  return lines.join('\n').replace(/(`+)[\s\S]*?\1/g, '');
}

function checkSiteLinks(file, text) {
  let count = 0;
  for (const match of proseOf(text).matchAll(/https?:\/\/[^\s<>()[\]"'`]+/g)) {
    const url = match[0].replace(/[.,;:!?]+$/, '');
    if (!url.startsWith(SITE_ROOT_URL) && url !== `${SITE_ORIGIN}${BASE_PREFIX}`) continue;
    count += 1;
    const sitePath = new URL(url).pathname;
    if (!distFileFor(sitePath)) errors.push(`${file} links a page that is not in dist: ${url}`);
  }
  return count;
}

/** Relative links of a markdown file in dist (the API twins link each other so). */
function checkRelativeLinks(file, text) {
  let count = 0;
  for (const match of proseOf(text).matchAll(/\]\(([^)\s]+)\)/g)) {
    const href = match[1];
    if (/^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith('/') || href.startsWith('#')) continue;
    const target = path.resolve(path.dirname(file), decodeURIComponent(href.split('#')[0]));
    count += 1;
    if (!fs.existsSync(target) && !fs.existsSync(path.join(target, 'index.html'))) {
      errors.push(`${path.relative(DIST_DIR, file)} links ${href}, which is not in dist`);
    }
  }
  return count;
}

let agentLinks = 0;
const llmsTxtPath = path.join(DIST_DIR, 'llms.txt');
const llmsFullPath = path.join(DIST_DIR, 'llms-full.txt');
if (!fs.existsSync(llmsTxtPath)) {
  errors.push('Missing dist/llms.txt');
} else {
  const llms = fs.readFileSync(llmsTxtPath, 'utf8');
  const lines = llms.split('\n');
  if (!/^# \S/.test(lines[0] ?? '')) errors.push('llms.txt must start with an H1 (`# Name`)');
  const afterTitle = lines.slice(1).find((line) => line.trim() !== '');
  if (!afterTitle?.startsWith('> ')) errors.push('llms.txt must follow its H1 with a `>` blockquote summary');
  if (!/^## /m.test(llms)) errors.push('llms.txt has no `##` sections of links');
  agentLinks += checkSiteLinks('llms.txt', llms);
}
if (!fs.existsSync(llmsFullPath)) {
  errors.push('Missing dist/llms-full.txt');
} else {
  agentLinks += checkSiteLinks('llms-full.txt', fs.readFileSync(llmsFullPath, 'utf8'));
}

// 6. Markdown twins (guides and API): each starts with an H1, and its links resolve.
const twinFiles = markdownFiles.filter((f) => {
  const rel = path.relative(DIST_DIR, f).split(path.sep).join('/');
  return rel.startsWith('docs/') || rel.startsWith('api/') || rel === 'api.md';
});
for (const twin of twinFiles) {
  const rel = path.relative(DIST_DIR, twin);
  const text = fs.readFileSync(twin, 'utf8');
  if (!/^# \S/.test(text)) errors.push(`Markdown twin ${rel} does not start with an H1`);
  agentLinks += checkSiteLinks(rel, text);
  agentLinks += checkRelativeLinks(twin, text);
}

// 7. Root-only files exist exactly when the site is at the root of its domain.
const robotsPath = path.join(DIST_DIR, 'robots.txt');
if (BASE_PREFIX === '') {
  if (!fs.existsSync(robotsPath)) {
    errors.push('Missing dist/robots.txt (the site is at the root of its domain)');
  } else {
    const robots = fs.readFileSync(robotsPath, 'utf8');
    for (const line of ['User-agent: *', 'Content-Signal: ', 'Allow: /', `Sitemap: ${SITE_ORIGIN}/sitemap-index.xml`]) {
      if (!robots.split('\n').some((l) => l.startsWith(line))) errors.push(`robots.txt lacks \`${line.trim()}\``);
    }
    if (!fs.existsSync(path.join(DIST_DIR, 'sitemap-index.xml'))) {
      errors.push('robots.txt names sitemap-index.xml, which is not in dist');
    }
  }
} else if (fs.existsSync(robotsPath)) {
  errors.push(`dist/robots.txt is written although the site lives under ${BASE_ROOT}, where no crawler reads it`);
}

// 8. The API reference: its data, a page, a twin and a category for every package.
const apiManifestPath = path.join(DIST_DIR, 'api', 'data', 'manifest.json');
let apiPackages = 0;
if (!fs.existsSync(apiManifestPath)) {
  errors.push('Missing dist/api/data/manifest.json (the API reference data)');
} else {
  const manifest = JSON.parse(fs.readFileSync(apiManifestPath, 'utf8'));
  const catalogPath = path.join(DIST_DIR, 'api', 'index.html');
  const catalog = fs.existsSync(catalogPath) ? fs.readFileSync(catalogPath, 'utf8') : '';
  if (!catalog) errors.push('Missing dist/api/index.html (the API catalog)');
  for (const file of ['api/data/symbols.json', 'api.md', 'api/llms.txt']) {
    if (!fs.existsSync(path.join(DIST_DIR, file))) errors.push(`Missing dist/${file}`);
  }
  for (const pkg of manifest.packages) {
    apiPackages += 1;
    if (!fs.existsSync(path.join(DIST_DIR, 'api', pkg.id, 'index.html'))) errors.push(`No page for API package ${pkg.id}`);
    if (!fs.existsSync(path.join(DIST_DIR, 'api', `${pkg.id}.md`))) errors.push(`No markdown for API package ${pkg.id}`);
    if (!fs.existsSync(path.join(DIST_DIR, 'api', 'data', 'pkg', `${pkg.id}.json`))) errors.push(`No data for API package ${pkg.id}`);
    const card = new RegExp(`<a\\b[^>]*data-package="${pkg.id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}"[^>]*>`).exec(catalog)?.[0];
    if (!card || !/data-category="[^"]+"/.test(card)) errors.push(`API package ${pkg.id} has no category in the catalog`);
  }
}

// 9. The Agent Skill: at the root of a domain, the discovery index's digest is the file's.
const skillPath = path.join(DIST_DIR, 'skills', 'ebe', 'SKILL.md');
const wellKnown = path.join(DIST_DIR, '.well-known');
if (BASE_PREFIX === '') {
  if (fs.existsSync(skillPath)) {
    const indexPath = path.join(wellKnown, 'agent-skills', 'index.json');
    if (!fs.existsSync(indexPath)) {
      errors.push('Missing dist/.well-known/agent-skills/index.json (the site is at the root of its domain)');
    } else {
      const index = JSON.parse(fs.readFileSync(indexPath, 'utf8'));
      for (const skill of index.skills ?? []) {
        const served = path.join(DIST_DIR, skill.url.replace(/^\//, ''));
        if (!fs.existsSync(served)) {
          errors.push(`index.json names ${skill.url}, which is not in dist`);
          continue;
        }
        const digest = `sha256:${createHash('sha256').update(fs.readFileSync(served)).digest('hex')}`;
        if (skill.digest !== digest) errors.push(`index.json gives ${skill.url} the digest ${skill.digest}; the file's is ${digest}`);
        if (!skill.description) errors.push(`index.json gives ${skill.name} no description`);
      }
    }
  }
} else if (fs.existsSync(wellKnown)) {
  errors.push(`dist/.well-known is written although the site lives under ${BASE_ROOT}`);
}

// 10. No two files differ only in case: they would be one file on macOS and Windows.
const byLowerCase = new Map();
for (const file of files) {
  const key = file.toLowerCase();
  if (byLowerCase.has(key)) errors.push(`Paths that differ only in case: ${path.relative(DIST_DIR, byLowerCase.get(key))} and ${path.relative(DIST_DIR, file)}`);
  else byLowerCase.set(key, file);
}

for (const warning of warnings) console.warn(`Site audit warning: ${warning}`);

if (errors.length > 0) {
  console.error('Site audit failed:\n' + errors.map((e) => `  - ${e}`).join('\n'));
  process.exit(1);
}

const bytes = (list) => list.reduce((sum, f) => sum + fs.statSync(f).size, 0);
const mb = (n) => `${(n / 1024 / 1024).toFixed(1)} MB`;
const largest = htmlFiles
  .map((f) => [path.relative(DIST_DIR, f), fs.statSync(f).size])
  .sort((a, b) => b[1] - a[1])
  .slice(0, 5)
  .map(([f, size]) => `${f} ${(size / 1024).toFixed(0)} KB`);
console.log(
  `dist: ${mb(bytes(files))} in ${files.length} files; Pagefind index ${mb(bytes(files.filter((f) => f.includes(`${path.sep}pagefind${path.sep}`))))}; largest pages: ${largest.join(', ')}.`,
);
console.log(
  `Site audit passed for ${SITE_ROOT_URL}: ${htmlFiles.length} HTML pages, ${cssFiles.length} CSS bundles, ${imageFiles.length} raster assets checked (only GoatCounter external, 0 broken links, Pagefind ready); ${advertisedTwins.size} markdown twins advertised, ${twinFiles.length} written; ${agentLinks} links in llms.txt, llms-full.txt and the twins resolve; ${apiPackages} API packages have a page, a twin, data and a category.`,
);
