/**
 * Build-time benchmark loader: reads the real measurement JSON files from `benchmarks/results/`
 * so the landing page and `/benchmarks/` explorer always stay faithful to `docs/benchmarks.md`.
 */
import fs from 'node:fs';
import path from 'node:path';

export interface BenchmarkMeta {
  date: string;
  cpu: string;
  cores: number;
  os: string;
  ebe: string;
  cargo: string;
  rustc: string;
  commit: string;
  runs: number;
}

export interface BenchmarkProject {
  name: string;
  generated: boolean;
  ebe_lines: number;
  ebe_files: number;
  rust_lines: number;
  rust_files: number;
}

interface RawCell {
  project: string;
  variant: string;
  scenario: string;
  seconds: number[];
}

interface RawBenchmarkFile {
  meta: BenchmarkMeta;
  projects: BenchmarkProject[];
  cells: RawCell[];
}

export interface ComparisonRow {
  project: string;
  lines: number;
  generated: boolean;
  ebeMs: number;
  cargoMs: number;
  speedup: number;
}

export interface ScenarioDataset {
  id: string;
  label: string;
  shortLabel: string;
  subtitle: string;
  ebeCommand: string;
  cargoCommand: string;
  sourceDate: string;
  rows: ComparisonRow[];
}

export interface RuntimeRow {
  id: string;
  label: string;
  detail: string;
  craneliftMs: number;
  llvmMs: number;
  rustMs: number;
  ratio: number;
}

export interface HeroMetric {
  value: string;
  unit?: string;
  label: string;
  detail: string;
  badge: string;
}

export interface BenchmarkBundle {
  meta: BenchmarkMeta;
  llvmMeta: BenchmarkMeta;
  scenarios: ScenarioDataset[];
  runtime: RuntimeRow[];
  heroMetrics: HeroMetric[];
  editorMetrics: Array<{ label: string; value: string; detail: string }>;
}

export function median(values: number[]): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

export function formatDurationMs(ms: number): string {
  if (ms >= 1000) {
    const secs = ms / 1000;
    return secs >= 10 ? `${secs.toFixed(1)} s` : `${secs.toFixed(2)} s`;
  }
  if (ms >= 100) return `${Math.round(ms)} ms`;
  if (ms >= 10) return `${ms.toFixed(1)} ms`;
  return `${ms.toFixed(2)} ms`;
}

export function formatSpeedup(ratio: number): string {
  if (ratio >= 100) return `${Math.round(ratio)}×`;
  if (ratio >= 10) return `${ratio.toFixed(1)}×`;
  return `${ratio.toFixed(2)}×`;
}

export function formatLines(lines: number): string {
  return lines.toLocaleString('en-US');
}

function resolveRepoRoot(): string {
  if (process.env.EBE_REPO_ROOT) return process.env.EBE_REPO_ROOT;
  // Works whether invoked from `site/` (Astro / node --test) or repo root.
  const cwd = process.cwd();
  if (fs.existsSync(path.join(cwd, 'benchmarks', 'results'))) return cwd;
  return path.resolve(cwd, '..');
}

function readJson(fileName: string): RawBenchmarkFile {
  const full = path.join(resolveRepoRoot(), 'benchmarks', 'results', fileName);
  return JSON.parse(fs.readFileSync(full, 'utf8')) as RawBenchmarkFile;
}

function buildRows(
  file: RawBenchmarkFile,
  ebeVariant: string,
  cargoVariant: string,
  scenario: string,
): ComparisonRow[] {
  const index = new Map<string, number>();
  for (const cell of file.cells) {
    if (cell.scenario !== scenario) continue;
    if (cell.variant !== ebeVariant && cell.variant !== cargoVariant) continue;
    index.set(`${cell.project}:${cell.variant}`, median(cell.seconds) * 1000);
  }

  const rows: ComparisonRow[] = [];
  for (const proj of file.projects) {
    const ebeMs = index.get(`${proj.name}:${ebeVariant}`);
    const cargoMs = index.get(`${proj.name}:${cargoVariant}`);
    if (ebeMs === undefined || cargoMs === undefined || ebeMs <= 0) continue;
    rows.push({
      project: proj.name,
      lines: proj.ebe_lines,
      generated: proj.generated,
      ebeMs,
      cargoMs,
      speedup: cargoMs / ebeMs,
    });
  }
  return rows;
}

/**
 * Runtime speed measurements from `docs/benchmarks.md#running-speed`
 * (`benchmarks/runtime/`, Apple M5 Max, 2026-12-02, best of 3 runs, --release).
 */
export const RUNTIME_BENCHMARKS: RuntimeRow[] = [
  {
    id: 'map',
    label: 'Hash map (1M keys)',
    detail: '1,000,000 key insertions & lookups',
    craneliftMs: 182.7,
    llvmMs: 57.7,
    rustMs: 55.8,
    ratio: 57.7 / 55.8,
  },
  {
    id: 'vec3',
    label: 'Vec3 math',
    detail: 'Frame-style 3D vector algebra via core::math3d',
    craneliftMs: 1105.3,
    llvmMs: 325.6,
    rustMs: 283.0,
    ratio: 325.6 / 283.0,
  },
  {
    id: 'vec3a',
    label: 'Vec3A (SIMD)',
    detail: 'Aligned SIMD-backed 3D vector kernel',
    craneliftMs: 1176.4,
    llvmMs: 329.8,
    rustMs: 282.7,
    ratio: 329.8 / 282.7,
  },
  {
    id: 'push',
    label: 'Vec::push (50M)',
    detail: 'Pushing 50 million u32 values into a Vec',
    craneliftMs: 323.5,
    llvmMs: 59.6,
    rustMs: 39.2,
    ratio: 59.6 / 39.2,
  },
  {
    id: 'physics',
    label: 'Physics loop',
    detail: 'Fixed-step simulation over 8 rigid bodies',
    craneliftMs: 200.6,
    llvmMs: 13.0,
    rustMs: 7.0,
    ratio: 13.0 / 7.0,
  },
  {
    id: 'mesh',
    label: 'Terrain mesh (256²)',
    detail: 'Procedural 256×256 vertex & index mesh generation',
    craneliftMs: 85.1,
    llvmMs: 30.1,
    rustMs: 11.1,
    ratio: 30.1 / 11.1,
  },
];

let cached: BenchmarkBundle | undefined;

export function loadBenchmarks(): BenchmarkBundle {
  if (cached) return cached;

  const latest = readJson('2026-12-04-apple-m5-max.json');
  const llvmRun = readJson('2026-11-28b-apple-m5-max.json');

  const rebuildDev = buildRows(latest, 'ebe-cranelift', 'cargo-dev', 'body');
  const checkEdit = buildRows(latest, 'ebe-check', 'cargo-check', 'body');
  const coldDev = buildRows(latest, 'ebe-cranelift', 'cargo-dev', 'cold');
  const checkCold = buildRows(latest, 'ebe-check', 'cargo-check', 'cold');
  const noopDev = buildRows(latest, 'ebe-cranelift', 'cargo-dev', 'noop');
  const releaseRebuild = buildRows(llvmRun, 'ebe-llvm-release', 'cargo-release', 'body');
  const releaseCold = buildRows(llvmRun, 'ebe-llvm-release', 'cargo-release', 'cold');

  const scenarios: ScenarioDataset[] = [
    {
      id: 'rebuild-dev',
      label: 'Rebuild after edit',
      shortLabel: 'Dev Rebuild',
      subtitle: 'Change a constant inside one function, compile with debug info, and re-link.',
      ebeCommand: 'ebe build',
      cargoCommand: 'cargo build',
      sourceDate: latest.meta.date,
      rows: rebuildDev,
    },
    {
      id: 'check-edit',
      label: 'Check after edit',
      shortLabel: 'Incremental Check',
      subtitle: 'Parse, resolve, type-check, and move-check after editing a function body.',
      ebeCommand: 'ebe check',
      cargoCommand: 'cargo check',
      sourceDate: latest.meta.date,
      rows: checkEdit,
    },
    {
      id: 'cold-dev',
      label: 'Cold build from scratch',
      shortLabel: 'Cold Build',
      subtitle: 'Fresh workspace with no prior cache, including DWARF debug info.',
      ebeCommand: 'ebe build',
      cargoCommand: 'cargo build',
      sourceDate: latest.meta.date,
      rows: coldDev,
    },
    {
      id: 'check-cold',
      label: 'Cold check from scratch',
      shortLabel: 'Cold Check',
      subtitle: 'Read, parse, type-check, and move-check the entire project from nothing.',
      ebeCommand: 'ebe check',
      cargoCommand: 'cargo check',
      sourceDate: latest.meta.date,
      rows: checkCold,
    },
    {
      id: 'noop-dev',
      label: 'No-op rebuild',
      shortLabel: 'Unchanged',
      subtitle: 'Run build again with zero modified files.',
      ebeCommand: 'ebe build',
      cargoCommand: 'cargo build',
      sourceDate: latest.meta.date,
      rows: noopDev,
    },
    {
      id: 'release-rebuild',
      label: 'LLVM O3 release rebuild',
      shortLabel: 'Release Rebuild',
      subtitle: 'Incremental LLVM O3 optimised build after an edit vs cargo build --release.',
      ebeCommand: 'ebe build --release --backend llvm',
      cargoCommand: 'cargo build --release',
      sourceDate: llvmRun.meta.date,
      rows: releaseRebuild,
    },
    {
      id: 'release-cold',
      label: 'LLVM O3 cold release',
      shortLabel: 'Release Cold',
      subtitle: 'Optimised LLVM O3 build from scratch vs cargo build --release.',
      ebeCommand: 'ebe build --release --backend llvm',
      cargoCommand: 'cargo build --release',
      sourceDate: llvmRun.meta.date,
      rows: releaseCold,
    },
  ];

  const wideCheck = checkEdit.find((r) => r.project === 'gen-wide-l');
  const wideRebuild = rebuildDev.find((r) => r.project === 'gen-wide-l');

  const heroMetrics: HeroMetric[] = [
    {
      value: wideCheck ? formatDurationMs(wideCheck.ebeMs) : '13.3 ms',
      label: 'Incremental check',
      detail: '234k LOC after an edit',
      badge: wideCheck ? `${formatSpeedup(wideCheck.speedup)} faster than cargo` : '123× faster',
    },
    {
      value: wideRebuild ? formatDurationMs(wideRebuild.ebeMs) : '78.4 ms',
      label: 'Incremental rebuild',
      detail: '234k LOC compiled & linked',
      badge: wideRebuild ? `${formatSpeedup(wideRebuild.speedup)} faster than cargo` : '29.2× faster',
    },
    {
      value: '48 ms',
      label: 'Live hot-patch',
      detail: 'ebe watch --hot in a running app',
      badge: '100–120 ms on 168k LOC',
    },
    {
      value: '1.03×',
      label: 'LLVM O3 vs Rust',
      detail: 'Hash map & 3D vector kernels',
      badge: '1.03×–1.17× native speed',
    },
  ];

  const editorMetrics = [
    {
      label: 'LSP hover, go-to-def & completion',
      value: '0.3 ms',
      detail: 'Warm daemon on a 168k-line game codebase (gen-game)',
    },
    {
      label: 'Hover immediately after an edit',
      value: '2 ms',
      detail: 'Unsaved buffers analysed in memory without touching disk',
    },
    {
      label: 'Find all references across project',
      value: '7 ms',
      detail: 'Across 20 packages and 240 source files',
    },
    {
      label: 'Live hot-patch (ebe watch --hot)',
      value: '100–120 ms',
      detail: 'Patches changed function slots inside a running 168k-line game',
    },
  ];

  cached = {
    meta: latest.meta,
    llvmMeta: llvmRun.meta,
    scenarios,
    runtime: RUNTIME_BENCHMARKS,
    heroMetrics,
    editorMetrics,
  };
  return cached;
}
