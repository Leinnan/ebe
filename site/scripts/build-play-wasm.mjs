import { execFileSync } from 'node:child_process';
import { realpathSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';

const site = path.resolve(import.meta.dirname, '..');
const repo = realpathSync(path.dirname(site));
const cargoHome = path.resolve(process.env.CARGO_HOME || path.join(homedir(), '.cargo'));
const sysroot = execFileSync('rustc', ['--print', 'sysroot'], { encoding: 'utf8' }).trim();
const separator = '\x1f';
const flags = process.env.CARGO_ENCODED_RUSTFLAGS?.split(separator)
  ?? (process.env.RUSTFLAGS ?? '').trim().split(/\s+/).filter(Boolean);

// Panic locations in the shipped module should identify the source without its local path.
for (const [from, to] of [[repo, '/ebe'], [cargoHome, '/cargo'], [sysroot, '/rust']]) {
  flags.push(`--remap-path-prefix=${from}=${to}`);
}

execFileSync('wasm-pack', ['build', '--target', 'web', '--release', '--out-dir', '../public/play-wasm', '--no-pack'], {
  cwd: path.join(site, 'wasm-play'),
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.filter(Boolean).join(separator) },
  stdio: 'inherit',
});
rmSync(path.join(site, 'public/play-wasm/.gitignore'), { force: true });
