const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const script = fs.readFileSync(path.join(__dirname, '../src/assets/app.js'), 'utf8');

function viewer(fetch) {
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
        addEventListener() {},
        querySelectorAll() { return []; },
        querySelector() { return null; },
        replaceChildren() { this.innerHTML = ''; this.textContent = ''; },
      });
    }
    return elements.get(id);
  }

  const context = vm.createContext({
    TextEncoder, fetch,
    setTimeout() {}, clearTimeout() {},
    getComputedStyle() { return { getPropertyValue() { return ''; } }; },
    document: { getElementById: element, querySelectorAll() { return []; } },
    window: { addEventListener() {} },
  });
  const hooks = 'globalThis.viewer = { state, loadDiff, renderCallGraph, renderSource, renderTrace, '
    + 'buildSymbolIndex, rankSymbols, defaultCallSymbol, selectCallSymbol, renderOutline, trace, structure, '
    + 'initTraceStructure, changeStructurePage, selectTraceRegion, selectTraceFrame, fetchTimeline, '
    + 'refreshTraces, requestTrace, zoomFlame };';
  vm.runInContext(script.replace('  init();', hooks), context);
  return { ...context.viewer, element };
}

test('diff discards older responses and clears results before showing a failure', async () => {
  const pending = [];
  let revision = 2;
  const ui = viewer(async url => url === '/api/revision'
    ? { ok: true, json: async () => ({ revision, process_id: 1 }) }
    : new Promise(resolve => pending.push(resolve)));
  ui.state.revision = 2;
  ui.state.processId = 1;
  const diff = base_ref => ({
    base_ref, base_commit: '0'.repeat(40), head_revision: 2, scope: 'project', unresolved_calls: 0,
    symbol_changes: [], cosmetic_collapsed: 0, blast_radius: [],
    new_package_edges: [], new_violations: [], review_clusters: [],
  });

  const previous = ui.loadDiff('previous');
  const current = ui.loadDiff('current');
  pending[1]({ ok: true, json: async () => diff('current') });
  await current;
  pending[0]({ ok: true, json: async () => diff('previous') });
  await previous;
  assert.equal(ui.state.diff.base_ref, 'current');

  const stale = ui.loadDiff('stale');
  revision = 3;
  pending[2]({ ok: true, json: async () => diff('stale') });
  await stale;
  assert.equal(ui.state.diff, null);

  const failed = ui.loadDiff('invalid');
  pending[3]({ ok: false, text: async () => 'Invalid base' });
  await failed;
  assert.equal(ui.element('diff-changes-wrap').innerHTML, '');
  assert.equal(ui.element('diff-status').textContent, 'Invalid base');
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
  assert.match(svg, /class="cg-edge loop"><title>2 call sites: line 5, 6 · in a loop<\/title>/);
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
