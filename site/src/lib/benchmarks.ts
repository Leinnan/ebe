/**
 * Reads the measurement files in `benchmarks/results/` at build time, so the figures on the home
 * page and on `/benchmarks/` are the ones `docs/benchmarks.md` reports.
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
  badge?: string;
}

export interface Headline {
  checkMs: string;
  rebuildMs: string;
  lines: string;
}

export interface BenchmarkBundle {
  meta: BenchmarkMeta;
  llvmMeta: BenchmarkMeta;
  scenarios: ScenarioDataset[];
  runtime: RuntimeRow[];
  heroMetrics: HeroMetric[];
  headline: Headline;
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
    detail: 'Inserts and looks up 1,000,000 keys',
    craneliftMs: 182.7,
    llvmMs: 57.7,
    rustMs: 55.8,
    ratio: 57.7 / 55.8,
  },
  {
    id: 'vec3',
    label: 'Vec3 math',
    detail: 'Per-frame 3D vector math with core::math3d',
    craneliftMs: 1105.3,
    llvmMs: 325.6,
    rustMs: 283.0,
    ratio: 325.6 / 283.0,
  },
  {
    id: 'vec3a',
    label: 'Vec3A (SIMD)',
    detail: 'The same math with 16-byte aligned SIMD vectors',
    craneliftMs: 1176.4,
    llvmMs: 329.8,
    rustMs: 282.7,
    ratio: 329.8 / 282.7,
  },
  {
    id: 'push',
    label: 'Vec::push (50M)',
    detail: 'Pushes 50 million u32 values onto a Vec',
    craneliftMs: 323.5,
    llvmMs: 59.6,
    rustMs: 39.2,
    ratio: 59.6 / 39.2,
  },
  {
    id: 'physics',
    label: 'Physics loop',
    detail: 'Fixed-step simulation of 8 rigid bodies',
    craneliftMs: 200.6,
    llvmMs: 13.0,
    rustMs: 7.0,
    ratio: 13.0 / 7.0,
  },
  {
    id: 'mesh',
    label: 'Terrain mesh (256²)',
    detail: 'Generates the vertices and indices of a 256×256 grid',
    craneliftMs: 85.1,
    llvmMs: 30.1,
    rustMs: 11.1,
    ratio: 30.1 / 11.1,
  },
];

let cached: BenchmarkBundle | undefined;

export function loadBenchmarks(): BenchmarkBundle {
  if (cached) return cached;

  const latest = readJson('2026-12-15b-apple-m5-max.json');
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
      shortLabel: 'Rebuild',
      subtitle: 'Change a constant inside one function, then compile with debug info and link.',
      ebeCommand: 'ebe build',
      cargoCommand: 'cargo build',
      sourceDate: latest.meta.date,
      rows: rebuildDev,
    },
    {
      id: 'check-edit',
      label: 'Check after edit',
      shortLabel: 'Check',
      subtitle: 'Parse, resolve names, type-check and move-check after editing a function body.',
      ebeCommand: 'ebe check',
      cargoCommand: 'cargo check',
      sourceDate: latest.meta.date,
      rows: checkEdit,
    },
    {
      id: 'cold-dev',
      label: 'Cold build from scratch',
      shortLabel: 'Cold build',
      subtitle: 'Build a fresh workspace with no cache, including DWARF debug info.',
      ebeCommand: 'ebe build',
      cargoCommand: 'cargo build',
      sourceDate: latest.meta.date,
      rows: coldDev,
    },
    {
      id: 'check-cold',
      label: 'Cold check from scratch',
      shortLabel: 'Cold check',
      subtitle: 'Read, parse, type-check and move-check the whole project with no cache.',
      ebeCommand: 'ebe check',
      cargoCommand: 'cargo check',
      sourceDate: latest.meta.date,
      rows: checkCold,
    },
    {
      id: 'noop-dev',
      label: 'No-op rebuild',
      shortLabel: 'Unchanged',
      subtitle: 'Build again with no files changed.',
      ebeCommand: 'ebe build',
      cargoCommand: 'cargo build',
      sourceDate: latest.meta.date,
      rows: noopDev,
    },
    {
      id: 'release-rebuild',
      label: 'Release rebuild after edit',
      shortLabel: 'Release rebuild',
      subtitle: 'Optimized LLVM build after an edit, against cargo build --release.',
      ebeCommand: 'ebe build --release --backend llvm',
      cargoCommand: 'cargo build --release',
      sourceDate: llvmRun.meta.date,
      rows: releaseRebuild,
    },
    {
      id: 'release-cold',
      label: 'Cold release build',
      shortLabel: 'Cold release',
      subtitle: 'Optimized LLVM build with no cache, against cargo build --release.',
      ebeCommand: 'ebe build --release --backend llvm',
      cargoCommand: 'cargo build --release',
      sourceDate: llvmRun.meta.date,
      rows: releaseCold,
    },
  ];

  const wideCheck = checkEdit.find((r) => r.project === 'gen-wide-l');
  const wideRebuild = rebuildDev.find((r) => r.project === 'gen-wide-l');

  const wideLines = wideCheck ? wideCheck.lines : 234_000;
  const linesShort = `${Math.round(wideLines / 1000)},000`;
  const headline: Headline = {
    checkMs: wideCheck ? formatDurationMs(wideCheck.ebeMs) : '16.5 ms',
    rebuildMs: wideRebuild ? formatDurationMs(wideRebuild.ebeMs) : '87.1 ms',
    lines: linesShort,
  };
  const runtimeRatios = RUNTIME_BENCHMARKS.map((row) => row.ratio);
  const bestRatio = Math.min(...runtimeRatios);
  const worstRatio = Math.max(...runtimeRatios);

  const heroMetrics: HeroMetric[] = [
    {
      value: headline.checkMs,
      label: 'Check after an edit',
      detail: `ebe check on a ${linesShort}-line project`,
      badge: wideCheck ? `${formatSpeedup(wideCheck.speedup)} faster than cargo check` : undefined,
    },
    {
      value: headline.rebuildMs,
      label: 'Rebuild after an edit',
      detail: `Compile and link the same project`,
      badge: wideRebuild ? `${formatSpeedup(wideRebuild.speedup)} faster than cargo build` : undefined,
    },
    {
      value: '100–120 ms',
      label: 'Hot patch',
      detail: 'Replace one function in a running 168,000-line game',
    },
    {
      value: `${bestRatio.toFixed(2)}×`,
      label: 'Run time against Rust',
      detail: 'Hash map benchmark, LLVM release build',
      badge: `${worstRatio.toFixed(1)}× on the slowest of six benchmarks`,
    },
  ];

  const editorMetrics = [
    {
      label: 'Hover, go to definition and completion',
      value: '0.3 ms',
      detail: 'In a 168,000-line game, with the compiler process running',
    },
    {
      label: 'Hover right after an edit',
      value: '2 ms',
      detail: 'Unsaved files are analyzed in memory',
    },
    {
      label: 'Find all references',
      value: '7 ms',
      detail: 'Across 20 packages and 240 source files',
    },
    {
      label: 'Hot patch with ebe watch --hot',
      value: '100–120 ms',
      detail: 'Replaces the changed functions in the running game',
    },
  ];

  cached = {
    meta: latest.meta,
    llvmMeta: llvmRun.meta,
    scenarios,
    runtime: RUNTIME_BENCHMARKS,
    heroMetrics,
    headline,
    editorMetrics,
  };
  return cached;
}
