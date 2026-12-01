#!/usr/bin/env node
/**
 * `npm run api`: writes the API reference's data to `site/.api/` (`json/` and `markdown/`),
 * which `npm run build` then lays out as pages. Without it, the build uses the small
 * committed fixture in `src/api-fixture/`.
 *
 * - Normally it runs `ebe doc --libraries` in `site/api-workspace/`, a project that depends on
 *   every vendor package, so core and all of vendor/ are described in one go.
 * - With `EBE_API_RAW` (paths of `docs.json` files written on several systems with
 *   `ebe doc --libraries --format raw`, separated by the platform's path delimiter), it merges
 *   them with `ebe doc --merge` instead, which needs no project and no daemon.
 *
 * The compiler is `EBE_BIN`, else `../target/release/ebe`, else one built with
 * `cargo build --release -p ebe`. With neither a binary nor cargo, the fixture stays in use.
 */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const SITE = path.resolve(import.meta.dirname, '..');
const REPO = path.resolve(SITE, '..');
const WORKSPACE = path.join(SITE, 'api-workspace');
const OUT = path.join(SITE, '.api');
const STAGING = path.join(SITE, '.api.tmp');
const EXE = process.platform === 'win32' ? '.exe' : '';

function note(message) {
  console.log(`[api] ${message}`);
}

function fail(message) {
  console.error(`[api] ${message}`);
  process.exit(1);
}

function run(command, args, options = {}) {
  note(`$ ${[command, ...args].join(' ')}${options.cwd ? `   (in ${path.relative(REPO, options.cwd) || '.'})` : ''}`);
  return spawnSync(command, args, { stdio: 'inherit', ...options });
}

function hasCargo() {
  const probe = spawnSync('cargo', ['--version'], { stdio: 'ignore' });
  return probe.status === 0;
}

/** The ebe to run, or undefined when there is none and none can be built. */
function findCompiler() {
  if (process.env.EBE_BIN) {
    const bin = path.resolve(process.env.EBE_BIN);
    if (!fs.existsSync(bin)) fail(`EBE_BIN is ${bin}, which does not exist.`);
    return bin;
  }
  const release = path.join(REPO, 'target', 'release', `ebe${EXE}`);
  if (fs.existsSync(release)) {
    note(`using ${path.relative(SITE, release)} (set EBE_BIN to use another; rebuild it if it is older than your checkout)`);
    return release;
  }
  if (!hasCargo()) return undefined;
  const built = run('cargo', ['build', '--release', '-p', 'ebe'], { cwd: REPO });
  if (built.status !== 0) fail('cargo build --release -p ebe failed.');
  return release;
}

const compiler = findCompiler();
if (!compiler) {
  const kept = fs.existsSync(path.join(OUT, 'json', 'manifest.json'));
  note('No ebe binary (EBE_BIN, ../target/release/ebe) and no cargo to build one.');
  note(
    kept
      ? 'Keeping the site/.api written before; delete it to build from the committed fixture.'
      : 'The site builds its API pages from the committed fixture in src/api-fixture/ (four packages).',
  );
  process.exit(0);
}

fs.rmSync(STAGING, { recursive: true, force: true });
const formats = ['--format', 'json', '--format', 'markdown', '--deny-warnings', '--out', STAGING];
const raw = (process.env.EBE_API_RAW ?? '')
  .split(path.delimiter)
  .map((p) => p.trim())
  .filter(Boolean);

let status;
if (raw.length > 0) {
  for (const file of raw) {
    if (!fs.existsSync(file)) fail(`EBE_API_RAW names ${file}, which does not exist.`);
  }
  note(`merging the docs of ${raw.length} systems`);
  status = run(compiler, ['doc', '--merge', ...raw.map((p) => path.resolve(p)), ...formats]).status;
} else {
  try {
    status = run(compiler, ['doc', '--libraries', ...formats], { cwd: WORKSPACE }).status;
  } finally {
    // The daemon the run started for site/api-workspace is not needed any more.
    run(compiler, ['daemon', 'stop'], { cwd: WORKSPACE, stdio: 'ignore' });
  }
}

if (status !== 0) {
  fs.rmSync(STAGING, { recursive: true, force: true });
  fail('ebe doc failed; site/.api is unchanged. A stale binary may not know these options: build the current one, or set EBE_BIN.');
}
for (const part of ['json/manifest.json', 'json/symbols.json', 'markdown']) {
  if (!fs.existsSync(path.join(STAGING, part))) fail(`ebe doc wrote no ${part} in ${STAGING}.`);
}

fs.rmSync(OUT, { recursive: true, force: true });
fs.renameSync(STAGING, OUT);

const manifest = JSON.parse(fs.readFileSync(path.join(OUT, 'json', 'manifest.json'), 'utf8'));
note(
  `wrote site/.api: ${manifest.packages.length} packages of ${manifest.libraries.length} libraries, documented for ${manifest.target} by ${manifest.generator}.`,
);
