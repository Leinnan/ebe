const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const script = fs.readFileSync(path.join(__dirname, '../src/assets/app.js'), 'utf8');

function viewer(fetch, options = {}) {
  const elements = new Map();
  const drawing = {
    setTransform() {}, fillRect() {}, strokeRect() {}, fillText() {}, beginPath() {}, moveTo() {}, lineTo() {}, stroke() {},
    measureText(text) { return { width: text.length * 7 }; },
  };
  function element(id) {
    if (!elements.has(id)) {
      const classes = new Set();
      elements.set(id, {
        id, innerHTML: '', textContent: '', checked: true, value: '2', style: {}, dataset: {}, hidden: true,
        attributes: {},
        setAttribute(name, value) { this.attributes[name] = value; },
        classList: { toggle() {}, add: classes.add.bind(classes), contains: classes.has.bind(classes) },
        parentElement: { clientWidth: 400 },
        clientWidth: 400,
        getContext() { return drawing; },
        select() {}, blur() {},
        listeners: {},
        addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); },
        querySelectorAll() { return []; },
        querySelector() { return null; },
        replaceChildren() { this.innerHTML = ''; this.textContent = ''; },
      });
    }
    return elements.get(id);
  }

  const context = vm.createContext({
    TextEncoder, fetch,
    setTimeout: options.setTimeout || (() => {}), clearTimeout() {},
    getComputedStyle() { return { getPropertyValue() { return ''; } }; },
    document: { getElementById: element, querySelectorAll() { return []; } },
    window: { addEventListener() {} },
  });
  const hooks = 'globalThis.viewer = { state, loadDiff, loadGraph, renderCallGraph, renderSource, renderTrace, '
    + 'buildSymbolIndex, rankSymbols, defaultCallSymbol, selectCallSymbol, renderOutline, trace, structure, '
    + 'initTraceStructure, changeStructurePage, selectTraceRegion, selectTraceFrame, fetchTimeline, '
    + 'refreshTraces, requestTrace, zoomFlame, renderArch, renderHotspots, sortHotspots, showMoreHotspots, '
    + 'selectPackage, renderTypes, layeredLayout, renderCfg, toggleCfgBlock, renderErrorFlow, openChange, diffLines, '
    + 'focusCounts, callFilters, renderCallMeta, renderTraceTables, renderFunctions, traceName, renderCoverage, covColor };';
  vm.runInContext(script.replace('  init();', hooks), context);
  return { ...context.viewer, element };
}

const DIFF_FIELDS = {
  unresolved_calls: 0, symbol_changes: [], cosmetic_collapsed: 0, blast_radius: [],
  new_package_edges: [], removed_package_edges: [], new_call_edges: [], removed_call_edges: [],
  new_violations: [], review_clusters: [],
};
const testDiff = (base_ref, head_revision = 2) => ({
  base_ref, base_commit: '0'.repeat(40), head_revision, scope: 'project', ...DIFF_FIELDS,
});
const directResponse = (body, status = 200) => ({ ok: true, status, json: async () => body });
const graphAt = (revision) => ({
  name: 'demo', revision, analysis: { complete: true, active_rules: [], diagnostics: [] },
  metrics: { package_count: 1, file_count: 1, function_count: 0, total_lines: 0, cycle_count: 0, unchecked_functions: 0, hotspots: [] },
  packages: [], package_edges: [], violations: [], files: [], symbols: [], call_edges: [], type_edges: [], entry_points: [],
});
const flush = async (rounds = 20) => {
  for (let i = 0; i < rounds; i++) await Promise.resolve();
};

test('diff discards older responses and clears results before showing a failure', async () => {
  const pending = [];
  const ui = viewer(async (url, options) => {
    if (url === '/api/revision') return directResponse({ revision: 2, process_id: 1 });
    if (options?.method === 'POST') {
      assert.equal(options.headers['X-Ebe-Inspect'], '1');
      return new Promise(resolve => pending.push(resolve));
    }
    assert.fail(`unexpected request ${url}`);
  });
  ui.state.revision = 2;
  ui.state.processId = 1;
  ui.state.graph = { symbols: [], call_edges: [] };

  const previous = ui.loadDiff('previous');
  const current = ui.loadDiff('current');
  pending[1](directResponse(testDiff('current')));
  await current;
  pending[0](directResponse(testDiff('previous')));
  await previous;
  assert.equal(ui.state.diff.base_ref, 'current');

  const stale = ui.loadDiff('stale');
  ui.state.revision = 3;
  pending[2](directResponse(testDiff('stale', 2)));
  await stale;
  assert.equal(ui.state.diff, null);
  assert.match(ui.element('diff-error').textContent, /saved revision changed/);
  assert.equal(ui.element('diff-run-btn').disabled, false);

  ui.state.revision = 2;
  const failed = ui.loadDiff('invalid');
  pending[3]({ ok: false, status: 400, statusText: 'Bad Request', text: async () => 'Invalid base' });
  await failed;
  assert.equal(ui.element('diff-changes-wrap').innerHTML, '');
  assert.equal(ui.element('diff-error').textContent, 'Invalid base');
  assert.equal(ui.element('diff-error').hidden, false);
  assert.equal(ui.element('diff-run-btn').disabled, false);
  assert.equal(ui.element('diff-run-btn').textContent, 'Compute Semantic Diff');
});

test('a diff job reports stages, disables the button, and accepts a direct response', async () => {
  let ui;
  let polls = 0;
  let stageBeforeDone = '';
  let loadingBeforeDone = '';
  const uiRef = () => ui;
  ui = viewer(async (url, options) => {
    if (url.startsWith('/api/diff?base=HEAD') && options?.method === 'POST') {
      assert.equal(options.headers['X-Ebe-Inspect'], '1');
      return directResponse({ generation: 3, base_ref: 'HEAD', scope: 'project' }, 202);
    }
    if (url === '/api/diff/status?generation=3') {
      polls++;
      if (polls === 1) {
        return directResponse({ loading: true, stage: 'Analyzing base workspace' }, 202);
      }
      stageBeforeDone = uiRef().element('diff-status').textContent;
      loadingBeforeDone = uiRef().element('diff-changes-wrap').innerHTML;
      return directResponse(testDiff('HEAD', 1));
    }
    assert.fail(`unexpected request ${url}`);
  }, { setTimeout: (fn) => queueMicrotask(fn) });
  ui.state.revision = 1;
  ui.state.processId = 1;
  ui.state.graph = { symbols: [], call_edges: [] };
  const running = ui.loadDiff('HEAD');
  assert.equal(ui.element('diff-run-btn').disabled, true);
  assert.equal(ui.element('diff-run-btn').textContent, 'Computing…');
  await running;
  assert.equal(polls, 2);
  assert.equal(stageBeforeDone, 'Analyzing base workspace');
  assert.match(loadingBeforeDone, /class="diff-loading"/);
  assert.match(loadingBeforeDone, /Analyzing base workspace/);
  assert.equal(ui.element('diff-run-btn').disabled, false);
  assert.equal(ui.element('diff-run-btn').textContent, 'Compute Semantic Diff');
  assert.equal(ui.element('diff-error').hidden, true);
  assert.equal(ui.state.diff.base_ref, 'HEAD');
  assert.match(ui.element('diff-status').textContent, /000000000000/);

  const direct = viewer(async (url, options) => {
    assert.equal(url, '/api/diff?base=main&scope=project');
    assert.equal(options.method, 'POST');
    assert.equal(options.headers['X-Ebe-Inspect'], '1');
    return directResponse(testDiff('main', 1));
  });
  direct.state.revision = 1;
  direct.state.processId = 1;
  direct.state.graph = { symbols: [], call_edges: [] };
  await direct.loadDiff('main');
  assert.equal(direct.state.diff.base_ref, 'main');
});

test('a graph reload while a diff is in flight reruns the diff for the new revision', async () => {
  let revision = 1;
  const diffRequests = [];
  const ui = viewer(async (url, options) => {
    if (url === '/api/revision') return directResponse({ revision, process_id: 1 });
    if (url === '/api/graph?scope=project') return directResponse(graphAt(revision));
    if (url.startsWith('/api/diff?base=') && options?.method === 'POST') {
      const base = new URL(url, 'http://localhost').searchParams.get('base');
      return new Promise(resolve => diffRequests.push({ base, resolve }));
    }
    assert.fail(`unexpected request ${url}`);
  });
  await ui.loadGraph();
  assert.equal(ui.state.graph.revision, 1);
  const first = ui.loadDiff('HEAD');
  await flush();
  assert.equal(diffRequests.length, 1);
  assert.equal(diffRequests[0].base, 'HEAD');

  revision = 2;
  await ui.loadGraph();
  await flush();
  assert.equal(diffRequests.length, 2, 'the reload starts a new diff');
  diffRequests[1].resolve(directResponse(testDiff('HEAD', 2)));
  await flush(40);
  assert.equal(ui.state.diff.head_revision, 2);
  assert.equal(ui.state.diffRef, 'HEAD');

  diffRequests[0].resolve(directResponse(testDiff('HEAD', 1)));
  await first;
  assert.equal(ui.state.diff.head_revision, 2, 'the superseded diff does not replace the newer result');
  assert.equal(ui.state.revision, 2);
});

test('a diff requested while the graph is loading waits for the loaded revision', async () => {
  let resolveGraph;
  let diffPosts = 0;
  const ui = viewer(async (url, options) => {
    if (url === '/api/revision') return directResponse({ revision: 1, process_id: 1 });
    if (url === '/api/graph?scope=project') {
      return new Promise(resolve => { resolveGraph = resolve; });
    }
    if (url.startsWith('/api/diff?base=') && options?.method === 'POST') {
      diffPosts++;
      return directResponse(testDiff('HEAD', 1));
    }
    assert.fail(`unexpected request ${url}`);
  });
  const loading = ui.loadGraph();
  await flush();
  const diff = ui.loadDiff('HEAD');
  await flush();
  assert.equal(diffPosts, 0, 'the diff waits for the graph');
  resolveGraph(directResponse(graphAt(1)));
  await loading;
  await flush(40);
  await diff;
  assert.equal(diffPosts, 1);
  assert.equal(ui.state.diff.head_revision, 1);
  assert.equal(ui.element('diff-error').hidden, true);
});

test('a graph failure while a diff was requested shows the error in the diff panel', async () => {
  const ui = viewer(async (url) => {
    if (url === '/api/revision') return directResponse({ revision: 1, process_id: 1 });
    if (url === '/api/graph?scope=project') {
      return { ok: false, status: 500, statusText: 'Internal Server Error', text: async () => 'daemon unavailable' };
    }
    assert.fail(`unexpected request ${url}`);
  });
  ui.state.diffRef = 'HEAD';
  await ui.loadGraph();
  assert.match(ui.element('diff-error').textContent, /Cannot compute a diff: daemon unavailable/);
  assert.equal(ui.element('diff-error').hidden, false);
  assert.equal(ui.element('diff-run-btn').disabled, false);
  assert.equal(ui.element('diff-status').textContent, 'Diff failed.');
});

test('diff errors show in the alert banner, including multi-line and empty-body errors', async () => {
  let body = 'analysis for HEAD is incomplete\nsrc/main.ebe:1: missing_function';
  let status = 400;
  let statusText = 'Bad Request';
  const ui = viewer(async (url, options) => {
    assert.ok(url.startsWith('/api/diff?base=') && options?.method === 'POST');
    return { ok: false, status, statusText, text: async () => body };
  });
  ui.state.revision = 1;
  ui.state.processId = 1;
  ui.state.graph = { symbols: [], call_edges: [] };
  await ui.loadDiff('HEAD');
  assert.equal(ui.element('diff-error').textContent, body);
  assert.equal(ui.element('diff-error').hidden, false);
  assert.equal(ui.element('diff-changes-wrap').innerHTML, '');
  assert.equal(ui.element('diff-run-btn').disabled, false);

  body = '';
  status = 503;
  statusText = 'Service Unavailable';
  await ui.loadDiff('HEAD');
  assert.equal(ui.element('diff-error').textContent, 'HTTP 503 Service Unavailable');
  assert.equal(ui.element('diff-run-btn').disabled, false);
});

test('the base ref input submits with Enter and requests that ref', async () => {
  const requests = [];
  const ui = viewer(async (url, options) => {
    requests.push([url, options]);
    return directResponse(testDiff('main', 1));
  });
  ui.state.revision = 1;
  ui.state.processId = 1;
  ui.state.graph = { symbols: [], call_edges: [] };
  ui.element('diff-ref-input').value = 'main';
  let prevented = false;
  const [handler] = ui.element('diff-ref-input').listeners.keydown;
  handler({ key: 'Enter', preventDefault() { prevented = true; } });
  await flush();
  assert.equal(prevented, true);
  assert.deepEqual(requests.map(([url, options]) => [url, options.method]), [['/api/diff?base=main&scope=project', 'POST']]);
});

test('source tokens use UTF-8 byte offsets', () => {
  const ui = viewer();
  const text = '// 東京\nlet a = b;';
  const offset = Buffer.byteLength(text.slice(0, text.indexOf('b')));
  const source = ui.element('source');
  ui.renderSource(source, text, 2, 2, null, () => {}, [[offset, offset + 1]]);
  assert.ok(source.innerHTML.includes(`data-offset="${offset}">b</button>`));
});

const sym = (id, extra = {}) => ({
  id, name: id.split('::').pop(), qualified: id.replace(/^root::/, ''), package: id.includes('::') && !id.startsWith('root::') ? id.split('::')[0] : '',
  kind: 'fn', file: 'src/main.ebe', start_line: 1, end_line: 2, signature: `fn ${id}()`, cyclomatic: 1,
  fan_in: 0, fan_out: 0, is_test: false, ...extra,
});
const edge = (from, to, extra = {}) => ({ from, to, kind: 'direct', file: 'src/main.ebe', line: 1, span: [0, 0], ...extra });

test('depth-two callees take one column per hop', () => {
  const ui = viewer();
  ui.state.graph = {
    symbols: ['A', 'B', 'C'].map((id) => sym(id)),
    call_edges: [edge('A', 'B'), edge('B', 'C')],
  };
  ui.state.callSymbol = 'A';
  ui.renderCallGraph();
  const svg = ui.element('call-svg-host').innerHTML;
  assert.equal((svg.match(/marker-end=/g) || []).length, 2);
  const x = (id) => Number(new RegExp(`data-key="${id}" transform="translate\\(([\\d.]+),`).exec(svg)[1]);
  assert.ok(x('A') < x('B') && x('B') < x('C'), svg);
});

test('callees follow the source and edges show loops and repeated sites', () => {
  const ui = viewer();
  ui.state.graph = {
    symbols: ['main', 'zeta', 'alpha'].map((id) => sym(`root::${id}`)),
    call_edges: [
      edge('root::main', 'root::zeta', { line: 3, span: [30, 31] }),
      edge('root::main', 'root::alpha', { line: 5, span: [50, 51], loop_depth: 1 }),
      edge('root::main', 'root::alpha', { line: 6, span: [60, 61], loop_depth: 1, conditional: true }),
    ],
  };
  ui.state.callSymbol = 'root::main';
  ui.element('call-depth').value = '1';
  ui.renderCallGraph();
  const svg = ui.element('call-svg-host').innerHTML;
  assert.ok(svg.indexOf('data-key="root::zeta"') < svg.indexOf('data-key="root::alpha"'), 'zeta is called first');
  assert.match(svg, /class="cg-edge loop" data-kind="direct"><title>2 call sites: line 5, 6 · in a loop<\/title>/);
  assert.match(svg, />↻ ×2<\/text>/);
});

test('the explorer starts at the primary entry point, not the first main by name', () => {
  const ui = viewer();
  const graph = {
    symbols: [sym('bench::main', { is_entry: true }), sym('root::main', { is_entry: true }), sym('root::helper', { fan_out: 9 })],
    entry_points: [{ symbol_id: 'root::main', kind: 'main', primary: true }, { symbol_id: 'bench::main', kind: 'bin', name: 'bench', primary: false }],
    call_edges: [],
  };
  assert.equal(ui.defaultCallSymbol(graph), 'root::main');
  assert.equal(ui.defaultCallSymbol({ ...graph, entry_points: [] }), 'root::main');
  assert.equal(ui.defaultCallSymbol({ ...graph, symbols: graph.symbols.slice(2), entry_points: [] }), 'root::helper');
});

test('the picker ranks name matches and lists entry points first', () => {
  const ui = viewer();
  const graph = {
    symbols: [
      sym('root::update_all'), sym('root::main'), sym('world::World::update', { kind: 'method', package: 'world', file: 'src/world/world.ebe', start_line: 9 }),
      sym('world::refresh', { package: 'world', file: 'src/world/world.ebe', start_line: 3 }),
      sym('root::update_test', { is_test: true }), sym('core::update', { package: 'core', file: 'core/x.ebe' }),
      sym('root::Point', { kind: 'struct' }),
    ],
    entry_points: [{ symbol_id: 'root::main', kind: 'main', primary: true }],
  };
  const index = ui.buildSymbolIndex(graph);
  assert.ok(!index.some((e) => e.id === 'root::Point'), 'only functions');
  const ranked = JSON.parse(JSON.stringify(ui.rankSymbols(index, 'update').map((r) => r.item.id)));
  assert.deepEqual(ranked.slice(0, 3), ['world::World::update', 'core::update', 'root::update_all']);
  assert.equal(ranked.at(-1), 'root::update_test');
  assert.deepEqual(ui.rankSymbols(index, 'w upd').map((r) => r.item.id)[0], 'world::World::update');
  const empty = JSON.parse(JSON.stringify(ui.rankSymbols(index, '', ['world::refresh'])));
  assert.deepEqual(empty.slice(0, 3).map((r) => [r.group, r.item.id]),
    [['Entry points', 'root::main'], ['Recent', 'world::refresh'], ['root', 'root::update_all']]);
  assert.deepEqual(empty.filter((r) => r.group === 'world').map((r) => r.item.id), ['world::World::update']);
});

test('the outline nests calls in loops and leaves out what the filters hide', () => {
  const ui = viewer();
  ui.state.graph = { symbols: [sym('root::main'), sym('root::step'), sym('root::draw')], call_edges: [] };
  ui.element('filter-core').checked = false;
  const call = (target, line, extra = {}) => ({ kind: 'call', target, target_qualified: target, call_kind: 'direct', in_scope: true, line, span: [line, line], ...extra });
  ui.state.callOutline = {
    symbol_id: 'root::main', qualified: 'main', file: 'src/main.ebe', start_line: 1, end_line: 9,
    nodes: [
      { kind: 'loop', loop_kind: 'for', header: 'for i in 0..n', line: 2, span: [0, 9], children: [
        call('root::step', 3),
        { kind: 'if', cond: 'if i > 1', line: 4, span: [0, 0], children: [call('core::print_str', 5, { in_scope: false })] },
      ] },
      call('root::draw', 7),
    ],
  };
  ui.renderOutline();
  const html = ui.element('call-outline-host').innerHTML;
  assert.match(html, /<span class="ol-icon" aria-hidden="true">↻<\/span><code>for i in 0..n<\/code>/);
  assert.ok(html.indexOf('>step<') < html.indexOf('>draw<'));
  assert.doesNotMatch(html, /if i &gt; 1/, 'a branch whose only call is hidden goes');
  assert.match(html, /1 calls into core \(such as formatting and printing\) are hidden/);
});

test('flamegraph starts a child under its own parent', () => {
  const ui = viewer();
  const call = (name, inclusive_ns, children = []) => ({
    name, inclusive_ns, exclusive_ns: inclusive_ns, calls: 1, children,
  });
  ui.state.trace = {
    total_ns: 100, threads: [1], flame: [call('one', 60, [call('a', 30)]), call('two', 40, [call('b', 20)])],
    sequence: [], dynamic_edges: [],
  };
  ui.trace.flameRoots = ui.state.trace.flame;
  ui.element('panel-trace').classList.add('active');
  ui.renderTrace();
  const child = ui.trace.flameBars.find((b) => b.node.name === 'b');
  assert.deepEqual([child.depth, child.x0, child.x1], [1, 0.6, 0.8]);
});

test('switching recordings clears the viewer and discards late flame responses', async () => {
  const first = { generation: 1, name: 'first.ebetrace' };
  const second = { generation: 2, name: 'archive/second & third.ebetrace' };
  const node = { node: 1, name: 'old call', inclusive_ns: 30, exclusive_ns: 30, calls: 1 };
  const report = (total_ns, flame) => ({ total_ns, flame, threads: [1], sequence: [], dynamic_edges: [] });
  const ok = (body) => ({ ok: true, json: async () => body });
  let resolveZoom;
  let resolveReport;
  const ui = viewer(async (url, options) => {
    if (url === '/api/traces') return ok({ files: [first.name, second.name], active: first });
    if (url === '/api/trace?generation=1') return ok(report(30, [node]));
    if (url === '/api/trace/flame?node=1&budget=3000&generation=1') {
      return new Promise((resolve) => { resolveZoom = resolve; });
    }
    if (url === '/api/trace/load?file=archive%2Fsecond%20%26%20third.ebetrace') {
      assert.equal(options.method, 'POST');
      assert.equal(options.headers['X-Ebe-Inspect'], '1');
      return ok(second);
    }
    if (url === '/api/trace?generation=2') {
      return new Promise((resolve) => { resolveReport = resolve; });
    }
    assert.fail(`unexpected request ${url}`);
  });

  await ui.refreshTraces();
  assert.match(ui.element('trace-file').innerHTML, /second &amp; third\.ebetrace/);
  assert.equal(ui.state.trace.total_ns, 30);
  const zoom = ui.zoomFlame({ node, depth: 1 });
  ui.element('trace-file').value = second.name;
  ui.element('trace-detail').innerHTML = 'old call';
  ui.trace.lanes.set(1, {});
  ui.structure.frames = { items: [{}] };
  const loading = ui.requestTrace();
  await new Promise(setImmediate);
  assert.equal(ui.state.trace, null);
  assert.equal(ui.trace.view, null);
  assert.equal(ui.trace.lanes.size, 0);
  assert.equal(ui.structure.frames, null);
  assert.equal(ui.element('trace-detail').innerHTML, '');

  resolveReport(ok(report(60, [])));
  await loading;
  resolveZoom(ok([node]));
  await zoom;
  assert.equal(ui.state.trace.total_ns, 60);
  assert.equal(ui.trace.flameRoots.length, 0);
  assert.equal(ui.trace.flameStack.length, 0);
  assert.match(ui.element('trace-active').textContent, /second & third\.ebetrace/);
});

test('selecting regions filters frames and selecting a frame zooms its timeline', async () => {
  const memory = { live_bytes: 64, peak_bytes: 96, allocated_bytes: 32, allocations: 1 };
  const region = { id: 2, name: '<Gameplay>', depth: 0, start_ns: 100, end_ns: 600, complete: true, streams: [
    { stream_id: 1, frames: 30, complete_frames: 29, measured_frames: 28, median_duration_ns: 10, median_memory: memory },
  ] };
  const frame = { stream_id: 1, number: 26, start_ns: 310, end_ns: 330, complete: true, memory };
  const requests = [];
  const ui = viewer(async (url) => {
    const parsed = new URL(url, 'http://localhost');
    const params = parsed.searchParams;
    requests.push(parsed);
    if (parsed.pathname.endsWith('/regions')) return { ok: true, json: async () => ({ total: 1, items: [region] }) };
    const start = params.has('start');
    const offset = Number(params.get('offset'));
    const items = start || offset === 25 ? [frame] : Array(25).fill(frame);
    return { ok: true, json: async () => ({ total: start ? 1 : 30, items }) };
  });
  ui.state.trace = { total_ns: 1000, thread_info: [], frame_segments: [
    { segment: 0, process_id: 9, region_count: 1, streams: [{ id: 1, name: 'ebegine' }] },
  ] };
  ui.trace.view = { start: 0, end: 1000 };
  ui.element('panel-trace').classList.add('active');
  await ui.initTraceStructure();
  assert.match(ui.element('trace-region-table').innerHTML, /&lt;Gameplay&gt;/);
  await ui.selectTraceRegion(region);
  assert.ok(requests.some((url) => url.pathname.endsWith('/frames') && url.searchParams.get('region') === '2'));
  assert.match(ui.element('trace-region-detail').innerHTML, /Median peak heap[\s\S]*96 B/);
  await ui.changeStructurePage('frame', 25);
  assert.equal(requests.findLast((url) => url.pathname.endsWith('/frames')).searchParams.get('offset'), '25');
  assert.match(ui.element('trace-frame-page').innerHTML, /26–26 of 30/);
  ui.selectTraceFrame(frame);
  assert.deepEqual([ui.trace.view.start, ui.trace.view.end], [310, 330]);
  assert.match(ui.element('trace-frame-detail').innerHTML, /Peak heap 96 B/);
  await ui.fetchTimeline();
  assert.ok(ui.structure.timelineHits.some((hit) => hit.kind === 'frame' && hit.item.number === 26));
});

// --- Call Explorer: edge kinds, filters and counts -------------------------------------------

const KIND_FILTER_IDS = ['filter-direct', 'filter-trait', 'filter-extern', 'filter-drop', 'filter-value',
  'filter-static', 'filter-glue', 'filter-indirect'];

/** A function that calls, dispatches, drops, passes a function and reads a static. */
function kindsGraph() {
  return {
    symbols: ['main', 'step', 'Shape::area', 'Circle::Shape::area', 'Guard::Drop::drop', 'triple', 'LIMIT', 'checks'].map((id) =>
      sym(`root::${id}`, id === 'checks' ? { is_test: true } : id === 'LIMIT' ? { kind: 'static' } : {})),
    call_edges: [
      edge('root::main', 'root::step', { line: 2 }),
      edge('root::main', 'root::Shape::area', { kind: 'dyn_dispatch', line: 3 }),
      edge('root::Shape::area', 'root::Circle::Shape::area', { kind: 'trait_impl', line: 3 }),
      edge('root::main', 'root::Guard::Drop::drop', { kind: 'implicit_drop', line: 4 }),
      edge('root::main', 'root::triple', { kind: 'fn_value', line: 5 }),
      edge('root::main', 'root::LIMIT', { kind: 'static_use', line: 6 }),
      edge('root::main', '<indirect>', { kind: 'closure_or_dyn', line: 7 }),
      edge('root::main', 'core::fmt::print', { line: 8 }),
      edge('root::checks', 'root::main', { line: 9 }),
    ],
  };
}

test('each kind of edge is drawn in its own style and named on the box', () => {
  const ui = viewer();
  ui.state.graph = kindsGraph();
  ui.state.callSymbol = 'root::main';
  ui.element('call-depth').value = '2';
  ui.renderCallGraph();
  const svg = ui.element('call-svg-host').innerHTML;
  const edgeOf = (kind) => new RegExp(`<g class="cg-edge ([^"]*)" data-kind="${kind}">.*?</g>`, 's').exec(svg);
  for (const [kind, cls, mark] of [['dyn_dispatch', 'dispatch', 'dyn'], ['trait_impl', 'impl', 'impl'],
    ['implicit_drop', 'drop', 'drop'], ['fn_value', 'value', 'passes'], ['static_use', 'static', 'static']]) {
    const found = edgeOf(kind);
    assert.ok(found, `an edge of kind ${kind}`);
    assert.ok(found[1].split(' ').includes(cls), `${kind} has the class ${cls}`);
    assert.ok(found[0].includes(`url(#call-arrow-${cls})`), `${kind} ends in its own arrow`);
    assert.ok(found[0].includes(`>${mark}`), `${kind} is named ${mark} on the line`);
  }
  assert.match(svg, /data-key="root::triple".*?passed, not called/s);
  assert.match(svg, /data-key="root::Circle::Shape::area".*?impl that may run/s);
  assert.match(svg, /data-key="root::Guard::Drop::drop".*?runs when a value drops/s);
  // a plain call has none of the marks
  assert.match(svg, /<g class="cg-edge" data-kind="direct">/);
});

test('the focus box and the badges give one fan-out, and each filter says what it hides', () => {
  const ui = viewer();
  const g = kindsGraph();
  ui.state.graph = g;
  ui.state.callSymbol = 'root::main';
  const counts = () => {
    ui.renderCallGraph();
    const meta = ui.renderCallMeta();
    const box = /class="cg-node focus".*?class="cg-sub"[^>]*>([^<]*)</s.exec(ui.element('call-svg-host').innerHTML)[1];
    const badge = /data-count="fan-out"[^>]*>fan-out (\d+)/.exec(ui.element('call-symbol-meta').innerHTML)[1];
    return { meta, box, badge: Number(badge), boxCallees: Number(/(\d+) callees?/.exec(box)[1]), boxCallers: Number(/(\d+) callers?/.exec(box)[1]) };
  };
  // everything shown: step, Shape::area, the destructor, triple, LIMIT and the call into core
  ui.element('filter-hide-tests').checked = false;
  let c = counts();
  assert.equal(c.badge, 6);
  assert.equal(c.boxCallees, 6);
  assert.equal(c.boxCallers, 1);
  assert.equal(c.meta.total, 0);
  for (const id of [...KIND_FILTER_IDS, 'filter-hide-tests', 'filter-core']) assert.equal(ui.element(`${id}-hidden`).textContent, '');

  // every way of switching filters off keeps the two numbers the same
  for (const off of [['filter-drop'], ['filter-value', 'filter-static'], ['filter-trait'], ['filter-direct'], ['filter-core'], KIND_FILTER_IDS]) {
    for (const id of [...KIND_FILTER_IDS, 'filter-core']) ui.element(id).checked = !off.includes(id);
    c = counts();
    assert.equal(c.badge, c.boxCallees, `filters off: ${off.join(', ')}`);
  }

  for (const id of [...KIND_FILTER_IDS, 'filter-core']) ui.element(id).checked = true;
  ui.element('filter-drop').checked = false;
  ui.element('filter-value').checked = false;
  ui.element('filter-indirect').checked = false;
  ui.element('filter-core').checked = false;
  ui.element('filter-hide-tests').checked = true;
  c = counts();
  assert.equal(c.badge, 3, 'step, Shape::area and LIMIT are left');
  assert.match(ui.element('call-symbol-meta').innerHTML, /fan-out 3 of 6/);
  assert.equal(ui.element('filter-drop-hidden').textContent, '(1 hidden)');
  assert.equal(ui.element('filter-value-hidden').textContent, '(1 hidden)');
  assert.equal(ui.element('filter-indirect-hidden').textContent, '(1 hidden)');
  assert.equal(ui.element('filter-core-hidden').textContent, '(1 hidden)');
  assert.equal(ui.element('filter-hide-tests-hidden').textContent, '(1 hidden)');
  assert.equal(ui.element('filter-static-hidden').textContent, '');
  assert.equal(c.meta.total, 5);
});

test('the outline names a passed function, a drop and a static as what they are', () => {
  const ui = viewer();
  ui.state.graph = kindsGraph();
  const node = (target, call_kind, line) => ({ kind: 'call', target, target_qualified: target.replace('root::', ''), call_kind, in_scope: true, line, span: [line, line] });
  ui.state.callOutline = {
    symbol_id: 'root::main', qualified: 'main', file: 'src/main.ebe', start_line: 1, end_line: 9,
    nodes: [node('root::step', 'direct', 2), node('root::triple', 'fn_value', 5), node('root::Guard::Drop::drop', 'implicit_drop', 4), node('root::LIMIT', 'static_use', 6)],
  };
  ui.renderOutline();
  let html = ui.element('call-outline-host').innerHTML;
  assert.match(html, /data-kind="fn_value".*?passed, not called/s);
  assert.match(html, /data-kind="implicit_drop".*?>drop</s);
  assert.match(html, /data-kind="static_use".*?>static</s);
  assert.doesNotMatch(/data-kind="direct".*?<\/li>/s.exec(html)[0], /passed, not called/);
  // the filter that hides the kind in the graph hides it here too
  ui.element('filter-value').checked = false;
  ui.renderOutline();
  html = ui.element('call-outline-host').innerHTML;
  assert.doesNotMatch(html, /passed, not called/);
});

// --- Semantic diff: the base beside the working tree ------------------------------------------

function diffViewer(sources) {
  const requested = [];
  const ui = viewer(async (url) => {
    requested.push(url);
    if (url === '/api/revision') return { ok: true, json: async () => ({ revision: 1, process_id: 1 }) };
    if (Object.hasOwn(sources, url)) return { ok: true, json: async () => ({ contents: sources[url] }) };
    assert.fail(`unexpected request ${url}`);
  });
  ui.state.revision = 1;
  ui.state.processId = 1;
  ui.state.graph = { symbols: [], call_edges: [] };
  return { ui, requested };
}
const COMMIT = 'c'.repeat(40);
const baseUrl = (file) => `/api/source?file=${encodeURIComponent(file)}&base_commit=${COMMIT}`;
const headUrl = (file) => `/api/source?file=${encodeURIComponent(file)}`;
const diffRows = (html) => [...html.matchAll(/<tr class="([^"]*)">(.*?)<\/tr>/gs)].map(([, cls, cells]) => ({
  cls,
  base: /data-side="base" data-line="(\d+)">([^<]*)</.exec(cells)?.slice(1) ?? null,
  head: /data-side="head" data-line="(\d+)">([^<]*)</.exec(cells)?.slice(1) ?? null,
}));

test('a changed function shows its base text beside the new one with the differing lines marked', async () => {
  const file = 'src/util/util.ebe';
  const { ui, requested } = diffViewer({
    [baseUrl(file)]: '// util\npub fn double(x: i32) -> i32 {\n    x * 2\n}\n',
    [headUrl(file)]: '// util\n\npub fn double(x: i32) -> i32 {\n    let twice = x + x;\n    twice\n}\n',
  });
  const change = {
    id: 'util::double', qualified: 'util::double', change: 'behavior_changed', file, line: 3,
    complexity_delta: 0, added_calls: [], removed_calls: [],
    base: { file, start_line: 2, end_line: 4 }, head: { file, start_line: 3, end_line: 6 },
  };
  ui.state.diff = { base_ref: 'HEAD', base_commit: COMMIT, symbol_changes: [change] };
  await ui.openChange(change, ui.state.diff);
  assert.ok(requested.includes(baseUrl(file)), 'the base text is asked for at the base commit');
  const html = ui.element('diff-source').innerHTML;
  const rows = diffRows(html);
  assert.deepEqual(rows[0], { cls: '', base: ['2', 'pub fn double(x: i32) -&gt; i32 {'], head: ['3', 'pub fn double(x: i32) -&gt; i32 {'] });
  const changed = rows.filter((r) => r.cls.includes('diff-changed'));
  assert.deepEqual(changed.map((r) => r.base?.[1] ?? null), ['    x * 2', null]);
  assert.deepEqual(changed.map((r) => r.head?.[1] ?? null), ['    let twice = x + x;', '    twice']);
  assert.deepEqual(rows.at(-1), { cls: '', base: ['4', '}'], head: ['6', '}'] });
  assert.match(html, /Base c{9}/);
  assert.match(html, /2 of 4 lines differ/);
});

test('a removed function shows its base text and an added one its new text', async () => {
  const file = 'src/util/util.ebe';
  const { ui } = diffViewer({
    [baseUrl(file)]: 'pub fn legacy() -> i32 {\n    7\n}\n',
    [headUrl(file)]: 'pub fn fresh() -> i32 {\n    8\n}\n',
  });
  const removed = { id: 'util::legacy', qualified: 'util::legacy', change: 'removed', file, line: 1, complexity_delta: -1,
    added_calls: [], removed_calls: [], base: { file, start_line: 1, end_line: 3 } };
  const added = { id: 'util::fresh', qualified: 'util::fresh', change: 'added', file, line: 1, complexity_delta: 1,
    added_calls: [], removed_calls: [], head: { file, start_line: 1, end_line: 3 } };
  ui.state.diff = { base_ref: 'HEAD', base_commit: COMMIT, symbol_changes: [removed, added] };
  await ui.openChange(removed, ui.state.diff);
  let rows = diffRows(ui.element('diff-source').innerHTML);
  assert.deepEqual(rows.map((r) => r.base?.[1]), ['pub fn legacy() -&gt; i32 {', '    7', '}']);
  assert.ok(rows.every((r) => r.head === null && r.cls.includes('has-del')));
  await ui.openChange(added, ui.state.diff);
  rows = diffRows(ui.element('diff-source').innerHTML);
  assert.deepEqual(rows.map((r) => r.head?.[1]), ['pub fn fresh() -&gt; i32 {', '    8', '}']);
  assert.ok(rows.every((r) => r.base === null && r.cls.includes('has-add')));
});

test('lines are paired around what changed', () => {
  const ui = viewer();
  const rows = JSON.parse(JSON.stringify(ui.diffLines(['a', 'b', 'c', 'd'], ['a', 'x', 'c', 'y', 'd'])));
  assert.deepEqual(rows.filter((r) => !r.changed).map((r) => [r.left, r.right]), [[0, 0], [2, 2], [3, 4]]);
  assert.deepEqual(rows.filter((r) => r.changed).flatMap((r) => [r.left, r.right]).filter((v) => v !== null).sort(), [1, 1, 3]);
});

// --- Coverage --------------------------------------------------------------------------------

const coverage = {
  symbol_hits: { 'util::parse': 3, 'util::unused': 0 },
  file_lines: { 'src/util/util.ebe': { 2: 3, 3: 0, 6: 0, 7: 0 }, 'src/main.ebe': { 1: 0, 2: 0, 3: 0, 4: 0, 5: 0, 6: 0, 7: 0, 8: 1 } },
  covered_lines: 2, total_lines: 12,
};

function archGraph(packages) {
  const pkg = (path, layer, extra = {}) => ({ path, layer, files: 1, symbols: 2, lines: 10, total_complexity: 3, fan_in: 0, fan_out: 0, in_cycle: false, has_unchecked: false, ...extra });
  return {
    name: 'demo', revision: 1, analysis: { complete: true, active_rules: [], diagnostics: [] },
    metrics: { package_count: packages.length, file_count: packages.length, function_count: 0, total_lines: 0, cycle_count: 0, unchecked_functions: 0, hotspots: [] },
    packages: packages.map(([path, layer]) => pkg(path, layer)),
    package_edges: packages.slice(1).map(([path]) => ({ from: packages[0][0], to: path })),
    violations: [], files: packages.map(([path]) => ({ path: path ? `src/${path}/${path}.ebe` : 'src/main.ebe', package: path, is_test: false })),
    symbols: [], call_edges: [],
  };
}

test('a source pane marks the lines that ran and the lines that did not', () => {
  const ui = viewer();
  ui.state.coverage = coverage;
  const pane = ui.element('pane');
  const text = 'pub fn parse() {\n    step();\n    other();\n}\n// note';
  ui.renderSource(pane, text, 1, 4, null, () => {}, [], 'src/util/util.ebe');
  const line = (n) => new RegExp(`<div class="src-line([^"]*)"[^>]*data-line="${n}"`).exec(pane.innerHTML)
    || new RegExp(`<div class="src-line([^"]*)"[^>]*>\\s*<span class="src-ln"[^>]*>\\s*${n}<`).exec(pane.innerHTML);
  assert.match(line(2)[1], /cov-hit/);
  assert.match(line(3)[1], /cov-miss/);
  assert.doesNotMatch(line(1)[1], /cov-/, 'a line with no code has no mark');
  assert.match(pane.innerHTML, /ran in a test.*did not run/s, 'the pane says what the marks mean');

  // off in the header: no marks, in any pane
  ui.element('coverage-toggle').checked = false;
  ui.renderSource(pane, text, 1, 4, null, () => {}, [], 'src/util/util.ebe');
  assert.doesNotMatch(pane.innerHTML, /cov-hit|cov-miss/);
  // a pane of a file the report does not have
  ui.element('coverage-toggle').checked = true;
  ui.renderSource(pane, text, 1, 4, null, () => {}, [], 'src/other.ebe');
  assert.doesNotMatch(pane.innerHTML, /cov-hit|cov-miss/);
});

test('packages show their coverage as a number and a tint that tells 0% from 12%', () => {
  const ui = viewer();
  ui.state.coverage = coverage;
  ui.state.graph = archGraph([['', 1], ['util', 0], ['geo', 0]]);
  ui.renderArch();
  const svg = ui.element('arch-svg-host').innerHTML;
  const box = (path) => new RegExp(`data-pkg="${path}".*?<rect[^>]*fill="([^"]+)".*?</g>`, 's').exec(svg);
  assert.match(box('util')[0], /class="pkg-cov"[^>]*>25%</);
  assert.match(box('')[0], /class="pkg-cov"[^>]*>13%</);
  assert.doesNotMatch(box('geo')[0], /pkg-cov/, 'no data is not 0%');
  assert.equal(box('geo')[1], '#161b22');
  assert.notEqual(box('util')[1], box('')[1]);
  assert.notEqual(ui.covColor(0, 15), ui.covColor(0.12, 15));
  assert.match(ui.element('arch-legend').innerHTML, /0% to 100%/);
  assert.match(ui.element('arch-detail').innerHTML, /<th>Cov<\/th>.*data-cov="25"/s);
});

// --- Architecture: hotspots and selection ------------------------------------------------------

test('the hotspot table sorts by any column and shows more than twenty rows', () => {
  const ui = viewer();
  ui.state.coverage = coverage;
  const g = archGraph([['', 0]]);
  g.symbols = Array.from({ length: 75 }, (_, i) => sym(`root::f${String(i).padStart(2, '0')}`, {
    cyclomatic: 1 + (i % 7), fan_in: i % 5, fan_out: (i * 3) % 11, lines: 4 + ((i * 13) % 40),
  }));
  g.symbols.push(sym('root::a_test', { is_test: true, cyclomatic: 99 }), sym('root::Point', { kind: 'struct' }));
  ui.state.graph = g;
  const table = () => [...ui.element('hotspots-wrap').innerHTML.matchAll(/<tr class="clickable" data-sym="([^"]+)"[^>]*>(.*?)<\/tr>/gs)]
    .map(([, id, cells]) => [id, ...[...cells.matchAll(/<td>(?:<strong>)?(\d+)/g)].map((m) => Number(m[1]))]);
  const sorted = (list, desc) => list.every((v, i) => i === 0 || (desc ? list[i - 1] >= v : list[i - 1] <= v));
  ui.renderHotspots();
  let rows = table();
  assert.equal(rows.length, 20);
  assert.ok(sorted(rows.map((r) => r[1]), true), 'by score first');
  assert.ok(!rows.some((r) => r[0] === 'root::a_test' || r[0] === 'root::Point'));
  assert.match(ui.element('hotspots-more').innerHTML, /20 of 75 functions.*data-hot-more="50".*data-hot-more="all"/s);

  // score, cc, in, out, lines
  for (const [key, column] of [['cyclomatic', 2], ['fan_in', 3], ['fan_out', 4], ['lines', 5]]) {
    ui.sortHotspots(key);
    assert.ok(sorted(table().map((r) => r[column]), true), `${key}, largest first`);
    assert.match(ui.element('hotspots-wrap').innerHTML, new RegExp(`data-hot-sort="${key}"[^>]*aria-sort="descending"`));
    ui.sortHotspots(key);
    assert.ok(sorted(table().map((r) => r[column]), false), `${key}, smallest first`);
  }
  ui.showMoreHotspots('50');
  assert.equal(table().length, 70);
  ui.showMoreHotspots('all');
  assert.equal(table().length, 75);
  assert.match(ui.element('hotspots-more').innerHTML, /75 of 75 functions/);
  assert.match(ui.element('hotspots-wrap').innerHTML, /data-hot-sort="cov"/, 'coverage has a column');
});

test('a package the new scope lacks is not left selected, and the panel follows the map', () => {
  const ui = viewer();
  ui.state.graph = archGraph([['', 1], ['util', 0], ['core/app', 0]]);
  ui.selectPackage('core/app');
  assert.match(ui.element('arch-svg-host').innerHTML, /class="node-box selected" data-pkg="core\/app"/);
  assert.match(ui.element('arch-detail').innerHTML, /Package: <code>core\/app<\/code>/);
  ui.selectPackage('util');
  assert.equal((ui.element('arch-svg-host').innerHTML.match(/node-box selected/g) || []).length, 1);
  assert.match(ui.element('arch-svg-host').innerHTML, /class="node-box selected" data-pkg="util"/);
  assert.match(ui.element('arch-detail').innerHTML, /Package: <code>util<\/code>/);

  // the scope changes to one without the package
  ui.state.selectedPkg = 'core/app';
  ui.state.graph = archGraph([['', 1], ['util', 0]]);
  ui.renderArch();
  assert.equal(ui.state.selectedPkg, null);
  assert.doesNotMatch(ui.element('arch-svg-host').innerHTML, /node-box selected/);
  assert.match(ui.element('arch-detail').innerHTML, /Packages \(2\)/);
});

test('the name filter marks the matching packages and says how many there are', () => {
  const ui = viewer();
  ui.state.graph = archGraph([['', 1], ['util', 0], ['geo', 0], ['geo/shapes', 0]]);
  ui.state.archFilter = 'GEO';
  ui.renderArch();
  assert.equal(ui.element('arch-filter-status').textContent, '2 of 4 packages match');
  const svg = ui.element('arch-svg-host').innerHTML;
  assert.match(svg, /data-pkg="util" opacity="0.25"/);
  assert.doesNotMatch(svg, /data-pkg="geo" opacity/);
  assert.match(ui.element('arch-detail').innerHTML, /Packages \(2 of 4\)/);
});

// --- Layered diagrams --------------------------------------------------------------------------

/** Points along the drawn path of a route: straight parts and the curves between rows. */
function samples(points) {
  const out = [];
  for (let i = 1; i < points.length; i++) {
    const [x0, y0] = points[i - 1], [x1, y1] = points[i];
    const mid = (y0 + y1) / 2;
    for (let k = 0; k <= 40; k++) {
      const t = k / 40, u = 1 - t;
      out.push(x0 === x1
        ? [x0, y0 + (y1 - y0) * t]
        : [u * u * u * x0 + 3 * u * u * t * x0 + 3 * u * t * t * x1 + t * t * t * x1, u * u * u * y0 + 3 * u * u * t * mid + 3 * u * t * t * mid + t * t * t * y1]);
    }
  }
  return out;
}

/** Fails when a route passes through a box it neither starts nor ends at. */
function assertNoEdgeThroughABox(layout) {
  assert.ok(layout.routes.length > 0);
  for (const route of layout.routes) {
    for (const [id, box] of layout.pos) {
      if (id === route.edge.from || id === route.edge.to) continue;
      const hit = samples(route.points).find(([x, y]) => x > box.x && x < box.x + box.w && y > box.y && y < box.y + box.h);
      assert.equal(hit, undefined, `${route.edge.from} -> ${route.edge.to} passes through ${id}`);
    }
  }
}

test('an edge that passes a row of boxes goes between them, also around a cycle', () => {
  const ui = viewer();
  const nodes = ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((id) => ({ id, w: 120, h: 40 }));
  const link = (from, to) => ({ from, to });
  const layout = ui.layeredLayout(nodes, [link('a', 'b'), link('a', 'c'), link('b', 'd'), link('c', 'd'), link('d', 'e'),
    link('a', 'e'), link('a', 'd'), link('e', 'b'), link('b', 'f'), link('a', 'f'), link('f', 'f')]);
  assertNoEdgeThroughABox(layout);
  assert.equal(layout.loops.length, 1);
  assert.ok(layout.routes.find((r) => r.edge.from === 'e' && r.edge.to === 'b').up, 'the edge that closes the cycle goes up');
  const y = (id) => layout.pos.get(id).y;
  assert.ok(y('a') < y('b') && y('b') < y('d') && y('d') < y('e'));
  assert.ok(layout.pos.has('g'), 'a box with no edge is placed too');
  const boxes = [...layout.pos.values()];
  for (const p of boxes) for (const q of boxes) {
    if (p !== q) assert.ok(p.x + p.w <= q.x || q.x + q.w <= p.x || p.y + p.h <= q.y || q.y + q.h <= p.y, 'boxes do not overlap');
  }
});

test('the types diagram routes edges around boxes and tells implementing from containing', () => {
  const ui = viewer();
  const type = (id, kind, extra = {}) => sym(id, { kind, signature: `${kind} ${id}`, ...extra });
  const names = ['Shape', 'Circle', 'Rect', 'Scene', 'Layer', 'Canvas', 'Brush', 'Stroke', 'Color', 'Palette'];
  const g = {
    symbols: names.map((n) => type(n, n === 'Shape' ? 'trait' : 'struct')),
    call_edges: [],
    type_edges: [
      ['Circle', 'Shape', 'trait_impl'], ['Rect', 'Shape', 'trait_impl'], ['Scene', 'Layer', 'field_contains'], ['Layer', 'Canvas', 'field_contains'],
      ['Scene', 'Canvas', 'field_contains'], ['Canvas', 'Circle', 'field_contains'], ['Scene', 'Circle', 'field_contains'], ['Brush', 'Stroke', 'field_contains'],
      ['Stroke', 'Color', 'field_contains'], ['Brush', 'Color', 'field_contains'], ['Palette', 'Color', 'field_contains'], ['Scene', 'Shape', 'field_contains'],
      ['Scene', 'Color', 'field_contains'],
    ].map(([from, to, kind]) => ({ from, to, kind })),
  };
  ui.state.graph = g;
  for (const id of ['type-only-drop', 'type-only-copy', 'type-only-reflect']) ui.element(id).checked = false;
  ui.element('type-filter').value = '';
  ui.renderTypes();
  assertNoEdgeThroughABox(ui.state.typesLayout);
  const svg = ui.element('types-svg-host').innerHTML;
  assert.equal((svg.match(/class="rel-edge implements"/g) || []).length, 2);
  assert.equal((svg.match(/class="rel-edge contains"/g) || []).length, 11);
  assert.match(svg, /class="rel-edge implements"[^>]*>.*?marker-end="url\(#rel-arrow-implements\)"/s);
  assert.match(svg, /class="rel-edge contains"[^>]*>.*?marker-end="url\(#rel-arrow-contains\)"/s);
});

test('the error diagram routes edges around boxes and draws each kind with a direction', () => {
  const ui = viewer();
  const ids = ['parse', 'read', 'load', 'start', 'main', 'retry', 'log'];
  ui.state.graph = { symbols: ids.map((id) => sym(id)), call_edges: [] };
  const flow = (from, to, kind, line) => ({ from, to, kind, error_type: 'ParseError', line });
  ui.state.errors = {
    nodes: ids.map((id, i) => ({ symbol_id: id, qualified: id, file: 'src/main.ebe', line: i + 1, error_type: id === 'main' || id === 'log' ? 'handled' : 'ParseError' })),
    edges: [flow('parse', 'read', 'propagates', 3), flow('read', 'load', 'propagates', 5), flow('load', 'start', 'propagates', 7),
      flow('start', 'main', 'handles', 9), flow('parse', 'main', 'handles', 10), flow('parse', 'start', 'propagates', 11),
      flow('read', 'main', 'discards', 12), flow('parse', 'retry', 'propagates', 13), flow('retry', 'main', 'handles', 14),
      flow('parse', 'parse', 'constructs', 2), flow('read', 'log', 'unresolved', 15), flow('parse', 'read', 'propagates', 4)],
  };
  ui.renderErrorFlow();
  assertNoEdgeThroughABox(ui.state.errorsLayout);
  const svg = ui.element('errors-svg-host').innerHTML;
  for (const kind of ['propagates', 'handles', 'discards', 'unresolved']) {
    assert.match(svg, new RegExp(`class="err-edge ${kind}"[^>]*>.*?marker-end="url\\(#err-arrow-${kind}\\)"`, 's'));
  }
  // the two lines of one edge are one arrow that names both
  assert.equal((svg.match(/data-from="parse" data-to="read"/g) || []).length, 1);
  assert.match(svg, /data-from="parse" data-to="read"><title>[^<]*line 3, 4/);
  assert.match(svg, /data-sym="main".*?returns no error/s);
  assert.equal((ui.element('errors-table-wrap').innerHTML.match(/<tr><td>/g) || []).length, 12, 'the table keeps every row');
});

// --- Control-flow graph ------------------------------------------------------------------------

test('a block shows every statement: listed, or counted and one click away', () => {
  const ui = viewer();
  const block = (id, summary, extra = {}) => ({
    id, start_line: id + 1, end_line: id + 1, summary, terminator: 'goto', is_loop_header: false, is_cleanup: false, is_diverging: false, calls: [], ...extra,
  });
  const five = ['a = 1', 'b = 2', 'c = a Add b', 'd = c Mul 3', 'e = d Sub 1'];
  ui.state.flow = {
    symbol_id: 'root::main', qualified: 'main', file: 'src/main.ebe', start_line: 1, end_line: 9,
    blocks: [block(0, five, { terminator: 'if e -> bb1 else bb2' }), block(1, ['f = 1'], { is_loop_header: true }), block(2, ['g = 2']), block(3, [], { terminator: 'return' })],
    edges: [{ from: 0, to: 1, kind: 'branch_true', label: 'true' }, { from: 0, to: 2, kind: 'branch_false', label: 'false' },
      { from: 1, to: 3, kind: 'goto', label: '' }, { from: 2, to: 3, kind: 'goto', label: '' }, { from: 1, to: 0, kind: 'loop_back', label: '' },
      { from: 0, to: 3, kind: 'drop_cleanup', label: '' }],
    ownership: [], locals: [],
  };
  ui.renderCfg();
  let svg = ui.element('cfg-svg-host').innerHTML;
  const first = () => /<g class="cfg-block[^"]*" data-block="0".*?<\/g>/s.exec(svg)[0];
  const title = /<title>(.*?)<\/title>/s.exec(first())[1];
  for (const statement of five) assert.ok(title.includes(statement), `the tooltip has "${statement}"`);
  assert.match(first(), /\+2 more statements/);
  assert.match(first(), /class="cfg-block[^"]*expandable/);
  assert.equal((first().match(/class="cfg-stmt"/g) || []).length, 3);

  ui.toggleCfgBlock(0);
  svg = ui.element('cfg-svg-host').innerHTML;
  const texts = [...first().matchAll(/class="cfg-stmt"[^>]*>([^<]*)</g)].map((m) => m[1]);
  assert.deepEqual(texts, five, 'all five statements are in the box');
  assert.doesNotMatch(first(), /more statements/);

  // edges follow the flow: the branches under the test, the loop's edge back up, nothing through a box
  assertNoEdgeThroughABox(ui.state.cfgLayout);
  const y = (id) => ui.state.cfgLayout.pos.get(id).y;
  assert.ok(y(0) < y(1) && y(1) === y(2) && y(2) < y(3));
  assert.ok(ui.state.cfgLayout.routes.find((r) => r.edge.kind === 'loop_back').up);
  for (const kind of ['branch_true', 'branch_false', 'goto', 'loop_back', 'drop_cleanup']) {
    assert.match(svg, new RegExp(`class="cfg-edge ${kind}"[^>]*>.*?marker-end="url\\(#cfg-arrow-${kind}\\)"`, 's'));
  }
  assert.match(svg, /class="cfg-edge-label"[^>]*>false</);
});

// --- Trace tables ------------------------------------------------------------------------------

test('trace tables name functions as the source does and say what the times are', () => {
  const ui = viewer();
  const fn = (index, symbol_id, name, pkg) => ({ index, symbol_id, name, package: pkg, calls: 1, self_ns: 10, inclusive_ns: 20, max_ns: 20, file: 'src/main.ebe', line: 1 });
  ui.state.trace = {
    total_ns: 368000, threads: [1, 2], flame: [{ name: 'main', inclusive_ns: 300000, exclusive_ns: 300000, calls: 1 }, { name: 'main::closure0', inclusive_ns: 200000, exclusive_ns: 200000, calls: 1 }],
    sequence: [],
    functions: [fn(0, '_E4_3_fib_0123456789abcdef', 'fib', 'util'), fn(1, '_E4_4_main', 'main', ''),
      fn(2, '_E3_4_area_1111111111111111', 'Circle::Shape::area', 'geo'), fn(3, '_E4_7_largest_2222222222222222', 'largest<i32>', 'util')],
    dynamic_edges: [
      { from: '_E4_3_fib_0123456789abcdef', to: '_E4_3_fib_0123456789abcdef', calls: 3544, total_ns: 164900 },
      { from: '_E4_4_main', to: '_E3_4_area_1111111111111111', calls: 1, total_ns: 84 },
      { from: '_E4_4_main', to: '_E4_7_largest_2222222222222222', calls: 1, total_ns: 42 },
      { from: '_E4_4_main', to: '_E4_6_helper_3333333333333333', calls: 1, total_ns: 42 },
    ],
  };
  ui.renderTraceTables();
  const html = ui.element('dynamic-edges-wrap').innerHTML;
  const cells = [...html.matchAll(/<code title="[^"]*">([^<]*)<\/code>/g)].map((m) => m[1]);
  assert.deepEqual(cells, ['util::fib', 'util::fib', 'main', 'geo::Circle::Shape::area', 'main', 'util::largest&lt;i32&gt;', 'main', 'helper']);
  assert.doesNotMatch(cells.join(' '), /_E\d/);
  assert.match(html, /<th title="[^"]*recursion[^"]*">Inclusive<\/th>/);
  assert.equal(ui.traceName('extern_symbol'), 'extern_symbol');

  // the flame graph says what its total is the sum of
  ui.trace.flameRoots = ui.state.trace.flame;
  ui.element('panel-trace').classList.add('active');
  ui.renderTrace();
  assert.match(ui.element('flame-status').textContent, /in traced calls summed over 2 threads \(the recording lasts 368\.0 µs\)/);
});
