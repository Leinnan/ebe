import assert from 'node:assert/strict';
import test from 'node:test';
import {
  formatDurationMs,
  formatSpeedup,
  loadBenchmarks,
  median,
} from '../src/lib/benchmarks.ts';

test('median handles odd and even arrays without mutating input', () => {
  const input = [9, 1, 5];
  assert.equal(median(input), 5);
  assert.deepEqual(input, [9, 1, 5]);
  assert.equal(median([4, 1, 3, 2]), 2.5);
  assert.equal(median([]), 0);
});

test('duration and speedup formatters produce readable tabular strings', () => {
  assert.equal(formatDurationMs(6.39), '6.39 ms');
  assert.equal(formatDurationMs(78.41), '78.4 ms');
  assert.equal(formatDurationMs(166.4), '166 ms');
  assert.equal(formatDurationMs(2290), '2.29 s');
  assert.equal(formatDurationMs(13360), '13.4 s');

  assert.equal(formatSpeedup(1.134), '1.13×');
  assert.equal(formatSpeedup(29.24), '29.2×');
  assert.equal(formatSpeedup(122.7), '123×');
});

test('loadBenchmarks loads real measurement JSONs with expected scenarios and projects', () => {
  const bundle = loadBenchmarks();
  assert.equal(bundle.meta.date, '2026-12-04');
  assert.equal(bundle.heroMetrics.length, 4);
  assert.equal(bundle.runtime.length, 6);

  const rebuild = bundle.scenarios.find((s) => s.id === 'rebuild-dev');
  assert.ok(rebuild, 'rebuild-dev scenario exists');
  assert.equal(rebuild.rows.length, 10);

  const wide = rebuild.rows.find((r) => r.project === 'gen-wide-l');
  assert.ok(wide, 'gen-wide-l row exists');
  assert.equal(wide.lines, 233589);
  assert.ok(wide.ebeMs > 50 && wide.ebeMs < 120, `unexpected gen-wide-l rebuild ms: ${wide.ebeMs}`);
  assert.ok(wide.speedup > 20, `expected >20x speedup, got ${wide.speedup}`);

  const check = bundle.scenarios.find((s) => s.id === 'check-edit');
  const wideCheck = check?.rows.find((r) => r.project === 'gen-wide-l');
  assert.ok(wideCheck && wideCheck.speedup > 100, 'expected >100x incremental check speedup on gen-wide-l');

  const releaseRebuild = bundle.scenarios.find((s) => s.id === 'release-rebuild');
  assert.ok(releaseRebuild && releaseRebuild.rows.length === 9, 'LLVM release scenario loaded');
});
