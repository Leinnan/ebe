/**
 * Where the API reference's data comes from, decided once for a build:
 * - `EBE_API_DIR`, to point at data written elsewhere (e.g. `/tmp/ebe-api`);
 * - `site/.api`, what `npm run api` writes;
 * - the committed fixture `src/api-fixture`, so the site builds without Rust.
 * Each holds `json/` (manifest.json, pkg/, symbols.json) and `markdown/`.
 */
import fs from 'node:fs';
import path from 'node:path';

/** @param {string} siteDir the Astro project, site/ */
export function resolveApiDataDir(siteDir) {
  const fromEnv = process.env.EBE_API_DIR;
  if (fromEnv) return { dir: path.resolve(fromEnv), source: `EBE_API_DIR (${path.resolve(fromEnv)})` };
  const built = path.join(siteDir, '.api');
  if (fs.existsSync(path.join(built, 'json', 'manifest.json'))) {
    return { dir: built, source: 'site/.api, from `npm run api`' };
  }
  return { dir: path.join(siteDir, 'src', 'api-fixture'), source: 'the committed fixture in src/api-fixture (run `npm run api` for the real data)' };
}
