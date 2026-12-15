(() => {
  const state = {
    scope: 'project',
    revision: 0,
    processId: null,
    root: '',
    graph: null,
    coverage: null,
    trace: null,
    diff: null,
    errors: null,
    selectedPkg: null,
    callSymbol: null,
    callQualified: '',
    callNotice: '',
    callTrail: [],
    callView: 'graph',
    callOutline: null,
    symbolIndex: [],
    searchIndex: [],
    flow: null,
    slice: null,
    traceLoading: null,
    reviewedClusters: new Set(),
    sourceCache: new Map(),
    archZoom: null,
    archFilter: '',
    archSize: null,
    archPos: new Map(),
    hot: { key: 'score', desc: true, limit: 20 },
    cfgExpanded: new Set(),
    diffChange: null,
    diffRef: null,
    diffLoading: false,
    graphLoading: false,
    graphError: null,
  };

  const $ = (id) => document.getElementById(id);
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const pkgLabel = (p) => (p ? p : 'root');

  async function responseError(res) {
    const body = await res.text();
    if (body && body.trim()) return new Error(body);
    return new Error(`HTTP ${res.status}${res.statusText ? ` ${res.statusText}` : ''}`);
  }

  async function api(url) {
    const res = await fetch(url);
    if (!res.ok) throw await responseError(res);
    return res.json();
  }

  let epoch = 0;
  let diffRunId = 0;
  let currentGraphLoad = null;
  const requests = new Map();
  function ticket(panel) {
    const currentEpoch = epoch;
    const token = Symbol(panel);
    requests.set(panel, token);
    return () => epoch === currentEpoch && requests.get(panel) === token;
  }

  async function atRevision(url) {
    const expected = state.revision;
    const processId = state.processId;
    const data = await api(url);
    const { revision, process_id } = await api('/api/revision');
    if (revision !== expected || process_id !== processId) throw new Error('Workspace changed. Refreshing saved results…');
    return data;
  }

  async function getSource(file) {
    if (state.sourceCache.has(file)) return state.sourceCache.get(file);
    const started = epoch;
    const data = await atRevision(`/api/source?file=${encodeURIComponent(file)}`);
    if (epoch === started) state.sourceCache.set(file, data.contents);
    return data.contents;
  }

  function activate(el, action, label) {
    el.setAttribute('tabindex', '0');
    el.setAttribute('role', 'button');
    if (label) el.setAttribute('aria-label', label);
    el.addEventListener('click', action);
    el.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        action();
      }
    });
  }

  function editorLinks(file, line) {
    if (!state.root || !file) return '';
    const abs = `${state.root.replace(/\/$/, '')}/${file}`;
    const l = Math.max(1, line || 1);
    return `<a href="vscode://file/${encodeURI(abs)}:${l}">VS Code</a><a href="zed://file/${encodeURI(abs)}:${l}">Zed</a>`;
  }

  // --- Coverage overlay --------------------------------------------------------------------
  const covOn = () => !!state.coverage && $('coverage-toggle').checked;

  /** How many of the instrumented lines `start..=end` of `file` ran, or null when none is instrumented. */
  function rangeCoverage(file, start, end) {
    const lines = state.coverage?.file_lines?.[file];
    if (!lines) return null;
    let hit = 0, total = 0;
    for (const [line, hits] of Object.entries(lines)) {
      const n = Number(line);
      if (n < start || n > end) continue;
      total++;
      if (hits > 0) hit++;
    }
    return total ? { hit, total } : null;
  }

  /** Line coverage of a function; one the report only names (`symbol_hits`) counts as one line. */
  function symCoverage(s) {
    const lines = rangeCoverage(s.file, s.start_line, s.end_line);
    if (lines) return lines;
    const hits = state.coverage?.symbol_hits;
    return hits && Object.hasOwn(hits, s.id) ? { hit: hits[s.id] > 0 ? 1 : 0, total: 1 } : null;
  }

  function pkgCoverage(g, pkgPath) {
    let hit = 0, total = 0;
    for (const f of g.files || []) {
      if (f.package !== pkgPath || f.is_test) continue;
      const c = rangeCoverage(f.path, 1, Infinity);
      if (c) { hit += c.hit; total += c.total; }
    }
    return total ? { hit, total } : null;
  }

  const covPct = (c) => Math.round((c.hit * 100) / c.total);
  /** From red at 0% to green at 100%, darker for the fill of a box. */
  const covColor = (ratio, light = 42) => `hsl(${Math.round(ratio * 120)}, 62%, ${light}%)`;

  function covCell(c) {
    if (!c) return '<td class="muted" title="No instrumented line">–</td>';
    const ratio = c.hit / c.total;
    return `<td class="cov-cell" data-cov="${covPct(c)}" title="${c.hit} of ${c.total} instrumented lines ran in the tests">`
      + `<span class="cov-bar"><i style="width:${covPct(c)}%;background:${covColor(ratio)}"></i></span>${covPct(c)}%</td>`;
  }

  const COV_LEGEND = '<span class="cov-legend"><span class="cov-key hit"></span>ran in a test'
    + '<span class="cov-key miss"></span>did not run<span class="cov-key none"></span>no code to count</span>';

  function switchTab(name) {
    document.querySelectorAll('.tab').forEach((b) => b.classList.toggle('active', b.dataset.tab === name));
    document.querySelectorAll('.panel').forEach((p) => p.classList.toggle('active', p.id === `panel-${name}`));
    if (name === 'calls' && !state.callSymbol && state.graph) {
      const id = defaultCallSymbol(state.graph);
      if (id) selectCallSymbol(id, { push: false });
    }
    if (name === 'types') renderTypes();
    if (name === 'trace') {
      refreshTraces();
      drawTrace();
      scheduleTimelineFetch(0);
    }
  }

  // --- 1. Architecture Map ------------------------------------------------------------------
  function renderArch() {
    const g = state.graph;
    if (!g) return;
    $('project-name').textContent = g.name;
    $('rev-pill').textContent = `Saved revision ${g.revision}`;
    const analysis = g.analysis;
    $('analysis-status').innerHTML = analysis.complete
      ? esc(analysis.active_rules.length ? `Active rules: ${analysis.active_rules.join(', ')}` : 'No architecture rules configured')
      : `<details><summary>Analysis incomplete (${analysis.diagnostics.length} diagnostics)</summary><ul>` +
        analysis.diagnostics.map((d) => `<li>${esc(d.file)}:${d.line} · ${esc(d.message)}</li>`).join('') + '</ul></details>';
    const m = g.metrics;
    const violClass = g.violations.length > 0 ? 'danger' : 'ok';
    const cycClass = m.cycle_count > 0 ? 'danger' : 'ok';
    $('arch-stats').innerHTML = `
      <div class="stat"><div class="k">Packages</div><div class="v">${m.package_count}</div></div>
      <div class="stat"><div class="k">Files</div><div class="v">${m.file_count}</div></div>
      <div class="stat"><div class="k">Functions</div><div class="v">${m.function_count}</div></div>
      <div class="stat"><div class="k">Lines</div><div class="v">${m.total_lines}</div></div>
      <div class="stat ${cycClass}"><div class="k">Cycles</div><div class="v">${m.cycle_count}</div></div>
      <div class="stat ${violClass}"><div class="k">Violations</div><div class="v">${g.violations.length}</div></div>
      <div class="stat"><div class="k">Unchecked</div><div class="v">${m.unchecked_functions}</div></div>
    `;

    // Layered DAG layout by `pkg.layer` (highest layer at top, layer 0 leaves at bottom).
    const layers = new Map();
    for (const p of g.packages) {
      const arr = layers.get(p.layer) || [];
      arr.push(p);
      layers.set(p.layer, arr);
    }
    const sortedLayers = [...layers.keys()].sort((a, b) => b - a);
    const boxW = 168, boxH = 54, gapX = 28, gapY = 66, pad = 28;
    const maxCols = Math.max(1, ...sortedLayers.map((l) => layers.get(l).length));
    const svgW = Math.max(580, pad * 2 + maxCols * boxW + (maxCols - 1) * gapX);
    const svgH = Math.max(240, pad * 2 + sortedLayers.length * boxH + Math.max(0, sortedLayers.length - 1) * gapY);

    const pos = new Map();
    sortedLayers.forEach((l, rowIdx) => {
      const row = layers.get(l);
      const rowW = row.length * boxW + (row.length - 1) * gapX;
      const startX = (svgW - rowW) / 2;
      const y = pad + rowIdx * (boxH + gapY);
      row.forEach((p, colIdx) => {
        pos.set(p.path, { x: startX + colIdx * (boxW + gapX), y, pkg: p });
      });
    });

    // a package that the scope no longer has cannot stay selected
    if (state.selectedPkg !== null && !pos.has(state.selectedPkg)) state.selectedPkg = null;
    const useCov = covOn();
    const matches = archMatches(g);
    const touches = (e) => state.selectedPkg !== null && (e.from === state.selectedPkg || e.to === state.selectedPkg);

    let edgesSvg = '';
    for (const e of g.package_edges) {
      const a = pos.get(e.from), b = pos.get(e.to);
      if (!a || !b) continue;
      const x1 = a.x + boxW / 2, y1 = a.y + boxH;
      const x2 = b.x + boxW / 2, y2 = b.y;
      const midY = (y1 + y2) / 2;
      const bad = e.violates_rule || e.in_cycle;
      // with a package selected (or a filter typed) the other edges step back
      const faded = (state.selectedPkg !== null && !touches(e)) || (matches && !(matches.has(e.from) && matches.has(e.to)));
      const stroke = bad ? '#f85149' : touches(e) ? '#58a6ff' : '#58a6ff66';
      const dash = bad ? 'stroke-dasharray="5,4"' : '';
      edgesSvg += `<path d="M${x1},${y1} C${x1},${midY} ${x2},${midY} ${x2},${y2}" fill="none" stroke="${stroke}" stroke-width="${e.violates_rule || touches(e) ? 2.2 : 1.5}" ${dash} ${faded ? 'opacity="0.12"' : ''} marker-end="url(#arrow)" />`;
    }

    let nodesSvg = '';
    for (const [path, { x, y, pkg }] of pos.entries()) {
      const selected = state.selectedPkg === path;
      const cov = useCov ? pkgCoverage(g, path) : null;
      const fill = cov ? covColor(cov.hit / cov.total, 15) : '#161b22';
      const stroke = pkg.in_cycle ? '#f85149' : selected ? '#58a6ff' : matches?.has(path) ? '#d29922' : '#30363d';
      const sw = selected || pkg.in_cycle || matches?.has(path) ? 2.2 : 1.2;
      const covMark = cov
        ? `<text class="pkg-cov" x="${x + boxW - 8}" y="${y + 21}" text-anchor="end" fill="#e6edf3" font-size="11" font-weight="600">${covPct(cov)}%</text>`
          + `<rect x="${x + 8}" y="${y + boxH - 8}" width="${boxW - 16}" height="3" rx="1.5" fill="#30363d"/>`
          + `<rect x="${x + 8}" y="${y + boxH - 8}" width="${((boxW - 16) * cov.hit / cov.total).toFixed(1)}" height="3" rx="1.5" fill="${covColor(cov.hit / cov.total)}"/>`
        : '';
      const tip = `${pkgLabel(path)}: ${pkg.files} files, ${pkg.symbols} symbols, complexity ${pkg.total_complexity}`
        + (cov ? `, ${cov.hit} of ${cov.total} lines ran in the tests` : useCov ? ', no coverage data' : '');
      nodesSvg += `
        <g class="node-box${selected ? ' selected' : ''}" data-pkg="${esc(path)}" ${matches && !matches.has(path) ? 'opacity="0.25"' : ''}>
          <title>${esc(tip)}</title>
          <rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="7" fill="${fill}" stroke="${stroke}" stroke-width="${sw}" />
          <text x="${x + 10}" y="${y + 21}" fill="#e6edf3" font-size="12" font-weight="600" font-family="ui-monospace,monospace">${esc(pkgLabel(path).slice(0, cov ? 15 : 20))}</text>
          <text x="${x + 10}" y="${y + 39}" fill="#8b949e" font-size="11">${pkg.files}f · ${pkg.symbols}s · cc ${pkg.total_complexity}${pkg.has_unchecked ? ' · ⚠' : ''}</text>${covMark}
        </g>`;
    }

    state.archSize = { w: svgW, h: svgH };
    state.archPos = new Map([...pos].map(([path, { x, y }]) => [path, { x, y, w: boxW, h: boxH }]));
    const scale = archScale();
    $('arch-svg-host').innerHTML = `
      <svg width="${Math.round(svgW * scale)}" height="${Math.round(svgH * scale)}" viewBox="0 0 ${svgW} ${svgH}">
        <defs><marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="#58a6ffaa"/></marker></defs>
        ${edgesSvg}${nodesSvg}
      </svg>`;
    $('arch-zoom-val').textContent = `${Math.round(scale * 100)}%`;
    $('arch-filter-status').textContent = matches ? `${matches.size} of ${g.packages.length} packages match` : '';
    $('arch-legend').innerHTML = useCov ? `Line coverage of each package: <span class="cov-scale"></span> 0% to 100%` : '';

    $('arch-svg-host').querySelectorAll('[data-pkg]').forEach((el) => {
      activate(el, () => selectPackage(el.dataset.pkg), `Package ${pkgLabel(el.dataset.pkg)}`);
    });

    renderHotspots();
    renderArchDetail();
  }

  /** The packages whose name has the text typed in the map's filter; null when nothing is typed. */
  function archMatches(g) {
    const q = state.archFilter.trim().toLowerCase();
    if (!q) return null;
    return new Set(g.packages.filter((p) => pkgLabel(p.path).toLowerCase().includes(q)).map((p) => p.path));
  }

  /** The map's zoom: what the user set, else the whole map in view (never larger than life). */
  function archScale() {
    if (state.archZoom) return state.archZoom;
    return archFit();
  }

  function archFit() {
    const size = state.archSize;
    const host = $('arch-svg-host');
    if (!size) return 1;
    // the host grows with the map up to 540px (style.css), so that is the height to fit
    return Math.max(0.2, Math.min(1, ((host.clientWidth || 800) - 4) / size.w, 534 / size.h));
  }

  /** Zoom the map to `scale` (null: fit it in view), keeping the point at (`cx`, `cy`) of the host in place. */
  function setArchZoom(scale, cx, cy) {
    const host = $('arch-svg-host');
    const before = archScale();
    state.archZoom = scale === null ? null : Math.max(0.2, Math.min(2.5, scale));
    const after = archScale();
    const svg = host.querySelector('svg');
    if (svg && state.archSize) {
      svg.setAttribute('width', Math.round(state.archSize.w * after));
      svg.setAttribute('height', Math.round(state.archSize.h * after));
      const x = cx ?? host.clientWidth / 2, y = cy ?? host.clientHeight / 2;
      host.scrollLeft = ((host.scrollLeft + x) / before) * after - x;
      host.scrollTop = ((host.scrollTop + y) / before) * after - y;
    }
    $('arch-zoom-val').textContent = `${Math.round(after * 100)}%`;
  }

  function scrollToPackage(path) {
    const box = state.archPos.get(path);
    const host = $('arch-svg-host');
    if (!box) return;
    const scale = archScale();
    host.scrollLeft = Math.max(0, (box.x + box.w / 2) * scale - host.clientWidth / 2);
    host.scrollTop = Math.max(0, (box.y + box.h / 2) * scale - host.clientHeight / 2);
  }

  /** Select `path` on the map and in the panel together; null goes back to the package list. */
  function selectPackage(path) {
    state.selectedPkg = path;
    renderArch();
  }

  // The same ranking as `ebe inspect hotspots` (HotspotEntry::score_of), over every function.
  const HOT_SCORE = 'Score = complexity × (callers + 1) + lines ÷ 4: a function that is hard to follow counts once for itself and once for each function that depends on it.';
  const HOT_COLUMNS = [
    ['score', 'Score', HOT_SCORE], ['qualified', 'Symbol', ''], ['cyclomatic', 'CC', 'Cyclomatic complexity: decisions written in the function, plus one'],
    ['fan_in', 'In', 'Functions that call or use it'], ['fan_out', 'Out', 'Functions it calls or uses'], ['lines', 'Lines', ''],
  ];
  function hotspotRows(g) {
    return g.symbols.filter((s) => (s.kind === 'fn' || s.kind === 'method') && !s.is_test)
      .map((s) => ({ ...s, score: s.cyclomatic * (s.fan_in + 1) + Math.floor(s.lines / 4), cov: covOn() ? symCoverage(s) : null }));
  }

  function renderHotspots() {
    const g = state.graph;
    if (!g) return;
    const { key, desc, limit } = state.hot;
    const withCov = covOn();
    const value = (r) => (key === 'cov' ? (r.cov ? r.cov.hit / r.cov.total : -1) : r[key]);
    const all = hotspotRows(g).sort((a, b) => {
      const x = value(a), y = value(b);
      const c = typeof x === 'string' ? x.localeCompare(y) : x - y;
      return (desc ? -c : c) || b.score - a.score || cmp(a.id, b.id);
    });
    const shown = all.slice(0, limit);
    const columns = withCov ? [...HOT_COLUMNS, ['cov', 'Cov', 'Lines of the function that ran in the tests']] : HOT_COLUMNS;
    const head = columns.map(([k, label, tip]) =>
      `<th data-hot-sort="${k}" tabindex="0" title="${esc(tip)}" class="${k === key ? 'sorted' : ''}" aria-sort="${k === key ? (desc ? 'descending' : 'ascending') : 'none'}">${label}${k === key ? (desc ? ' ▾' : ' ▴') : ''}</th>`).join('');
    const rows = shown.map((h) => `
      <tr class="clickable" data-sym="${esc(h.id)}" tabindex="0">
        <td><strong>${h.score}</strong></td>
        <td><code>${esc(h.qualified)}</code></td>
        <td>${h.cyclomatic}</td>
        <td>${h.fan_in}</td>
        <td>${h.fan_out}</td>
        <td>${h.lines}</td>
        ${withCov ? covCell(h.cov) : ''}
        <td class="muted">${esc(h.file)}:${h.start_line}</td>
      </tr>`).join('');
    const rest = all.length - shown.length;
    $('hotspots-wrap').innerHTML = `<table><thead><tr>${head}<th>Location</th></tr></thead><tbody>${rows}</tbody></table>`;
    $('hotspots-more').innerHTML = `<span class="muted">${shown.length} of ${all.length} functions</span>`
      + (rest > 0 ? `<button class="btn" type="button" data-hot-more="50">Show ${Math.min(50, rest)} more</button><button class="btn" type="button" data-hot-more="all">Show all</button>` : '')
      + (limit > 20 ? '<button class="btn" type="button" data-hot-more="reset">Show 20</button>' : '');
  }

  function sortHotspots(key) {
    state.hot = { ...state.hot, key, desc: state.hot.key === key ? !state.hot.desc : key !== 'qualified' };
    renderHotspots();
  }

  function showMoreHotspots(how) {
    state.hot.limit = how === 'all' ? Infinity : how === 'reset' ? 20 : state.hot.limit + Number(how);
    renderHotspots();
  }

  /** The side panel: the selected package, else the rule violations and every package. */
  function renderArchDetail() {
    const g = state.graph;
    if (state.selectedPkg !== null) return renderPkgDetail(state.selectedPkg);
    const matches = archMatches(g);
    const withCov = covOn();
    const packages = g.packages.filter((p) => !matches || matches.has(p.path))
      .slice().sort((a, b) => b.total_complexity - a.total_complexity || cmp(a.path, b.path));
    $('arch-detail').innerHTML =
      (g.violations.length ? `<div class="card-header"><h3>Rule Violations (${g.violations.length})</h3></div>` +
        g.violations.map((v) => `<div style="margin-bottom:8px"><span class="badge red">${esc(v.rule)}</span> ${esc(v.message)}</div>`).join('') : '') +
      `<div class="card-header"><h3>Packages (${packages.length}${matches ? ` of ${g.packages.length}` : ''})</h3><span class="muted">Click one to see its symbols</span></div>
      <div class="table-wrap tall"><table><thead><tr><th>Package</th><th>Files</th><th>Symbols</th><th>CC</th>${withCov ? '<th>Cov</th>' : ''}</tr></thead><tbody>
        ${packages.map((p) => `<tr class="clickable" data-pkg-row="${esc(p.path)}"><td><code>${esc(pkgLabel(p.path))}</code></td><td>${p.files}</td><td>${p.symbols}</td><td>${p.total_complexity}</td>${withCov ? covCell(pkgCoverage(g, p.path)) : ''}</tr>`).join('')}
      </tbody></table></div>`;
    $('arch-detail').querySelectorAll('[data-pkg-row]').forEach((tr) => {
      activate(tr, () => { selectPackage(tr.dataset.pkgRow); scrollToPackage(tr.dataset.pkgRow); });
    });
  }

  function renderPkgDetail(pkgPath) {
    const g = state.graph;
    const pkg = g.packages.find((p) => p.path === pkgPath);
    if (!pkg) return;
    const syms = g.symbols.filter((s) => s.package === pkgPath && !s.is_test);
    const withCov = covOn();
    const pkgCov = withCov ? pkgCoverage(g, pkgPath) : null;
    const isFn = (s) => s.kind === 'fn' || s.kind === 'method';
    const outEdges = g.package_edges.filter((e) => e.from === pkgPath);
    const inEdges = g.package_edges.filter((e) => e.to === pkgPath);
    const viols = g.violations.filter((v) => v.from === pkgPath || v.to === pkgPath);

    $('arch-detail').innerHTML = `
      <div class="card-header">
        <h3>Package: <code>${esc(pkgLabel(pkgPath))}</code></h3>
        <span class="pill">layer ${pkg.layer}</span>
        <button class="btn" type="button" id="arch-all-packages">All packages</button>
      </div>
      ${pkg.doc ? `<p class="muted">${esc(pkg.doc.slice(0, 240))}</p>` : ''}
      <div class="meta-badges">
        <span class="badge">${pkg.files} files</span>
        <span class="badge">${pkg.lines} lines</span>
        <span class="badge">fan-in ${pkg.fan_in}</span>
        <span class="badge">fan-out ${pkg.fan_out}</span>
        ${pkg.in_cycle ? '<span class="badge red">in cycle</span>' : ''}
        ${pkg.has_unchecked ? '<span class="badge amber">unchecked</span>' : ''}
        ${pkgCov ? `<span class="badge" title="${pkgCov.hit} of ${pkgCov.total} instrumented lines ran in the tests">coverage ${covPct(pkgCov)}%</span>` : ''}
      </div>
      ${viols.length ? `<div style="margin:8px 0">${viols.map((v) => `<div><span class="badge red">${esc(v.rule)}</span> ${esc(v.message)}</div>`).join('')}</div>` : ''}
      <div class="muted" style="margin:8px 0 4px">Depends on: ${outEdges.map((e) => `<code>${esc(pkgLabel(e.to))}</code>`).join(', ') || 'none'}</div>
      <div class="muted" style="margin-bottom:10px">Used by: ${inEdges.map((e) => `<code>${esc(pkgLabel(e.from))}</code>`).join(', ') || 'none'}</div>
      <div class="table-wrap">
        <table><thead><tr><th>Kind</th><th>Symbol</th><th>CC</th><th>In/Out</th>${withCov ? '<th>Cov</th>' : ''}</tr></thead><tbody>
          ${syms.map((s) => `<tr class="clickable" data-sym="${esc(s.id)}">
            <td><span class="badge">${esc(s.kind)}</span></td>
            <td><code title="${esc(s.qualified)}">${esc(shortName(s))}</code></td>
            <td>${s.cyclomatic || '-'}</td>
            <td>${s.fan_in}/${s.fan_out}</td>
            ${withCov ? (isFn(s) ? covCell(symCoverage(s)) : '<td></td>') : ''}
          </tr>`).join('')}
        </tbody></table>
      </div>`;
    $('arch-all-packages').addEventListener('click', () => selectPackage(null));
    $('arch-detail').querySelectorAll('[data-sym]').forEach((tr) => {
      activate(tr, () => {
        selectCallSymbol(tr.dataset.sym);
        switchTab('calls');
      });
    });
  }

  // --- 2. Call Explorer ---------------------------------------------------------------------
  const FN_KINDS = ['fn', 'method', 'externfn'];
  const cmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  const originRank = (file) => (file.startsWith('src/') ? 0 : file.startsWith('core/') ? 2 : 1);
  const pkgPrefix = (pkg) => (pkg ? `${pkg.replace(/\//g, '::')}::` : '');
  const isPseudo = (id) => id === '<indirect>' || id.startsWith('glue::');
  const scopeTag = (id) => (id === 'core' || id.startsWith('core::') ? 'core' : 'dep');

  /** A symbol's name inside its package: `Type::method` or `name`. */
  function shortName(s) {
    const prefix = pkgPrefix(s.package);
    return prefix && s.qualified.startsWith(prefix) ? s.qualified.slice(prefix.length) : s.qualified;
  }

  function symMap() {
    if (state.symByIdFor !== state.graph) {
      state.symById = new Map((state.graph?.symbols || []).map((s) => [s.id, s]));
      state.symByIdFor = state.graph;
    }
    return state.symById;
  }

  /** Search entries for the symbols of `g` whose kind is in `kinds` (all symbols when null). */
  function buildSymbolIndex(g, kinds = FN_KINDS) {
    const entryRank = new Map((g.entry_points || []).map((e, i) => [e.symbol_id, e.primary ? 0 : i + 1]));
    return g.symbols.filter((s) => !kinds || kinds.includes(s.kind)).map((s) => {
      const short = shortName(s);
      return {
        sym: s, id: s.id, short,
        nl: s.name.toLowerCase(), sl: short.toLowerCase(), ql: s.qualified.toLowerCase(),
        entry: entryRank.has(s.id) ? entryRank.get(s.id) : Infinity,
        origin: originRank(s.file), test: s.is_test ? 1 : 0,
      };
    });
  }

  function isSubsequence(text, q) {
    let i = 0;
    for (const c of text) if (c === q[i]) i++;
    return i === q.length;
  }

  // 0 exact · 1 name prefix · 2 path-segment prefix · 3 name substring · 4 path substring · 5 fuzzy
  function termScore(e, t) {
    if (e.nl === t || e.sl === t || e.ql === t) return 0;
    if (e.nl.startsWith(t)) return 1;
    if (e.sl.startsWith(t) || e.ql.startsWith(t) || e.ql.split('::').some((seg) => seg.startsWith(t))) return 2;
    if (e.nl.includes(t)) return 3;
    if (e.ql.includes(t)) return 4;
    if (isSubsequence(e.ql, t)) return 5;
    return -1;
  }

  function matchScore(e, query) {
    let total = 0;
    for (const t of query.toLowerCase().split(/\s+/).filter(Boolean)) {
      const score = termScore(e, t);
      if (score < 0) return -1;
      total += score;
    }
    return total;
  }

  const bySource = (a, b) => a.origin - b.origin || cmp(a.sym.package, b.sym.package) || a.test - b.test
    || cmp(a.sym.file, b.sym.file) || a.sym.start_line - b.sym.start_line;
  const byRelevance = (a, b) => (a.entry - b.entry || 0) || a.test - b.test || a.origin - b.origin
    || a.sym.qualified.length - b.sym.qualified.length || bySource(a, b);

  /**
   * Picker rows `{ group, item }`. A query ranks matches; an empty query lists the entry points,
   * recent picks, then every function by package (root first) in source order.
   */
  function rankSymbols(index, query, recent = []) {
    const q = query.trim();
    if (q) {
      return index.map((item) => ({ item, score: matchScore(item, q) }))
        .filter((r) => r.score >= 0)
        .sort((a, b) => a.score - b.score || byRelevance(a.item, b.item))
        .map(({ item }) => ({ group: null, item }));
    }
    const rows = [];
    const used = new Set();
    for (const item of index.filter((i) => i.entry !== Infinity).sort((a, b) => a.entry - b.entry)) {
      rows.push({ group: 'Entry points', item });
      used.add(item.id);
    }
    const byId = new Map(index.map((i) => [i.id, i]));
    for (const id of recent) {
      const item = byId.get(id);
      if (item && !used.has(id)) {
        rows.push({ group: 'Recent', item });
        used.add(id);
      }
    }
    for (const item of index.filter((i) => !used.has(i.id)).sort(bySource)) {
      rows.push({ group: pkgLabel(item.sym.package), item });
    }
    return rows;
  }

  const recentKey = () => `ebe-inspect:recent:${state.root}`;
  function recentIds() {
    try { return JSON.parse(globalThis.localStorage?.getItem(recentKey()) || '[]'); } catch { return []; }
  }
  function rememberRecent(id) {
    try {
      globalThis.localStorage?.setItem(recentKey(), JSON.stringify([id, ...recentIds().filter((x) => x !== id)].slice(0, 8)));
    } catch { /* storage unavailable */ }
  }

  function setPickerValue(input, sym, fallback = '') {
    const label = sym ? sym.qualified : fallback;
    input.value = label;
    if (input.dataset) {
      input.dataset.label = label;
      input.dataset.id = sym ? sym.id : fallback;
    }
  }

  const PICKER_LIMIT = 200;
  /** A searchable function picker (ARIA combobox) on `input`, listing into `list`. */
  function createSymbolPicker(input, list, onSelect) {
    let rows = [];
    let active = -1;
    const query = () => (input.value === input.dataset?.label ? '' : input.value);
    function render() {
      rows = rankSymbols(state.symbolIndex || [], query(), recentIds());
      const shown = rows.slice(0, PICKER_LIMIT);
      let html = '';
      let lastGroup = null;
      shown.forEach(({ group, item }, i) => {
        if (group && group !== lastGroup) {
          html += `<li class="picker-group" role="presentation">${esc(group)}</li>`;
          lastGroup = group;
        }
        const s = item.sym;
        html += `<li class="picker-row${i === active ? ' active' : ''}" role="option" id="${list.id}-${i}" data-index="${i}" aria-selected="${i === active}">`
          + `<span class="picker-name">${esc(item.short)}</span>`
          + (item.entry !== Infinity ? '<span class="badge green">entry</span>' : '')
          + (s.is_test ? '<span class="badge amber">test</span>' : '')
          + `<span class="badge">${esc(s.kind)}</span>`
          + `<span class="picker-where">${esc(pkgLabel(s.package))} · ${esc(s.file)}:${s.start_line}</span></li>`;
      });
      if (rows.length > shown.length) html += `<li class="picker-more" role="presentation">${rows.length - shown.length} more. Keep typing to narrow the list.</li>`;
      if (!rows.length) html += `<li class="picker-more" role="presentation">No function matches “${esc(query())}”.</li>`;
      list.innerHTML = html;
      input.setAttribute('aria-activedescendant', active >= 0 ? `${list.id}-${active}` : '');
      list.querySelector('.picker-row.active')?.scrollIntoView({ block: 'nearest' });
    }
    function open() {
      active = query() ? 0 : -1;
      render();
      list.hidden = false;
      input.setAttribute('aria-expanded', 'true');
    }
    function close(restore = true) {
      list.hidden = true;
      input.setAttribute('aria-expanded', 'false');
      input.setAttribute('aria-activedescendant', '');
      active = -1;
      if (restore) input.value = input.dataset?.label || '';
    }
    function choose(i) {
      const row = rows[i];
      if (!row) return;
      close(false);
      setPickerValue(input, row.item.sym);
      input.blur();
      onSelect(row.item.id);
    }
    input.addEventListener('focus', () => { input.select(); open(); });
    input.addEventListener('input', () => { active = query() ? 0 : -1; if (list.hidden) open(); else render(); });
    input.addEventListener('blur', () => close());
    input.addEventListener('keydown', (e) => {
      const visible = Math.min(rows.length, PICKER_LIMIT);
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        if (list.hidden) open();
        else { active = Math.min(visible - 1, active + 1); render(); }
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        active = Math.max(0, active - 1);
        render();
      } else if (e.key === 'Enter') {
        e.preventDefault();
        if (!list.hidden) choose(active >= 0 ? active : 0);
      } else if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        close();
        input.blur();
      }
    });
    // Keep the input focused while the list is clicked or scrolled.
    list.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const row = e.target.closest('.picker-row');
      if (row) choose(Number(row.dataset.index));
    });
    return { render, close };
  }

  /** Where the Call Explorer starts: the primary entry point, else the root `main`, else the
   * project function that calls the most others. */
  function defaultCallSymbol(g) {
    const ids = new Set(g.symbols.map((s) => s.id));
    const primary = (g.entry_points || []).find((e) => e.primary && ids.has(e.symbol_id));
    if (primary) return primary.symbol_id;
    const fns = g.symbols.filter((s) => (s.kind === 'fn' || s.kind === 'method') && !s.is_test);
    const rootMain = fns.find((s) => s.package === '' && s.name === 'main');
    if (rootMain) return rootMain.id;
    const own = fns.filter((s) => s.file.startsWith('src/'));
    return (own.length ? own : fns).slice().sort((a, b) => b.fan_out - a.fan_out || cmp(a.id, b.id))[0]?.id ?? null;
  }

  function hashSymbol() {
    if (typeof location === 'undefined') return null;
    const m = /(?:^#|&)calls=([^&]*)/.exec(location.hash);
    return m ? decodeURIComponent(m[1]) : null;
  }
  function writeHash(id, push) {
    if (typeof location === 'undefined' || typeof history === 'undefined') return;
    const hash = `#calls=${encodeURIComponent(id)}`;
    if (location.hash === hash) return;
    if (push) history.pushState(null, '', hash);
    else history.replaceState(null, '', hash);
  }

  function renderCallTrail() {
    const map = symMap();
    const items = state.callTrail.filter((id) => map.has(id));
    // the functions looked at, oldest first: a history, not a call path
    $('call-trail').innerHTML = (items.length ? '<span class="trail-label" title="The functions you looked at, oldest first. This is not a call path.">Visited:</span>' : '') + items.map((id) => {
      const s = map.get(id);
      return id === state.callSymbol
        ? `<strong title="${esc(s.qualified)}">${esc(shortName(s))}</strong>`
        : `<button class="trail-link" data-id="${esc(id)}" title="${esc(s.qualified)}">${esc(shortName(s))}</button>`;
    }).join('<span class="trail-sep" aria-hidden="true">·</span>');
    $('call-trail').querySelectorAll('.trail-link').forEach((b) => b.addEventListener('click', () => selectCallSymbol(b.dataset.id)));
  }

  /** Focus the Call Explorer on `id`. `push` adds a browser history entry for a new focus. */
  async function selectCallSymbol(id, { push = true } = {}) {
    const current = ticket('calls');
    const changed = state.callSymbol !== id;
    state.callSymbol = id;
    if (changed) {
      state.callOutline = null;
      if (push) state.callNotice = '';
    }
    clear(['call-svg-host', 'call-symbol-meta', 'call-editor-links', 'call-source-view']);
    $('call-source-title').textContent = 'Source';
    const sym = symMap().get(id);
    setPickerValue($('call-symbol-input'), sym, id);
    if (sym) {
      state.callQualified = sym.qualified;
      if (changed) {
        state.callTrail = [...state.callTrail.filter((x) => x !== id), id].slice(-8);
        rememberRecent(id);
      }
      writeHash(id, push && changed);
    }
    renderCallTrail();
    renderCallGraph();
    if (state.callView === 'outline') loadCallOutline();
    if (!sym) {
      $('call-source-view').textContent = 'Select a symbol in the current scope.';
      return;
    }
    $('call-source-title').textContent = `${sym.file}:${sym.start_line}`;
    $('call-editor-links').innerHTML = editorLinks(sym.file, sym.start_line);
    renderCallMeta();
    try {
      const text = await getSource(sym.file);
      if (!current()) return;
      renderSource($('call-source-view'), text, sym.start_line, sym.end_line, null, null, [], sym.file);
      // a `trait_impl` edge is at the impl's method, not at a call in this function
      const lines = (state.graph.call_edges || []).filter((e) => e.from === id && e.kind !== 'trait_impl' && e.kind !== 'implicit_drop').map((e) => e.line);
      markSourceLines('call-line', lines);
    } catch (err) {
      if (current()) $('call-source-view').textContent = err.message;
    }
  }

  function markSourceLines(cls, lines, scroll = false) {
    const set = new Set(lines);
    const view = $('call-source-view');
    view.querySelectorAll('.src-line').forEach((el) => el.classList.toggle(cls, set.has(Number(el.dataset.line))));
    if (scroll && lines.length) view.querySelector(`[data-line="${lines[0]}"]`)?.scrollIntoView({ block: 'center' });
  }

  // The edge kinds each filter of the toolbar shows.
  const KIND_FILTERS = {
    'filter-direct': ['direct'],
    'filter-trait': ['trait_dispatch', 'dyn_dispatch', 'trait_impl'],
    'filter-extern': ['extern_c'],
    'filter-drop': ['implicit_drop'],
    'filter-value': ['fn_value'],
    'filter-static': ['static_use'],
    'filter-glue': ['derived_glue'],
    'filter-indirect': ['closure_or_dyn'],
  };
  // How an edge of each kind is drawn and named. Kinds that are not calls written at the
  // place say so on the edge and on the box.
  const EDGE_KINDS = {
    direct: { cls: '', mark: '', sub: '' },
    extern_c: { cls: '', mark: '', sub: 'extern C' },
    trait_dispatch: { cls: 'dispatch', mark: 'trait', sub: 'through a trait' },
    dyn_dispatch: { cls: 'dispatch', mark: 'dyn', sub: 'through dyn' },
    trait_impl: { cls: 'impl', mark: 'impl', sub: 'impl that may run' },
    implicit_drop: { cls: 'drop', mark: 'drop', sub: 'runs when a value drops' },
    fn_value: { cls: 'value', mark: 'passes', sub: 'passed, not called' },
    static_use: { cls: 'static', mark: 'static', sub: 'static it uses' },
  };
  // Not targets a function calls: pseudo sites, and the impls behind a trait's method.
  const NOT_A_CALLEE = new Set(['derived_glue', 'closure_or_dyn', 'trait_impl']);

  function callFilters() {
    const allowed = new Set();
    for (const [id, kinds] of Object.entries(KIND_FILTERS)) if ($(id).checked) kinds.forEach((kind) => allowed.add(kind));
    return {
      allowed,
      maxDepth: Number($('call-depth').value),
      hideTests: $('filter-hide-tests').checked,
      core: $('filter-core').checked,
    };
  }
  const ALL_SHOWN = { allowed: new Set(Object.values(KIND_FILTERS).flat()), hideTests: false, core: true };

  /** Whether the filters `f` keep the function `id`: a test, or a function of core outside the scope. */
  function keepsTarget(id, f) {
    const s = symMap().get(id);
    return s ? !(f.hideTests && s.is_test) : !isPseudo(id) && (f.core || scopeTag(id) !== 'core');
  }

  /**
   * The functions next to `focusId` under the filters `f`: who calls or uses it, and what it
   * calls or uses. One count for the graph's focus box and the badges over the source; with
   * every filter on it is the model's fan-in and fan-out.
   */
  function focusCounts(g, focusId, f) {
    const callers = new Set(), callees = new Set();
    let impls = 0, sites = 0;
    for (const e of g.call_edges) {
      if (e.from !== focusId && e.to !== focusId) continue;
      if (!f.allowed.has(e.kind)) continue;
      if (e.kind === 'trait_impl') { if (e.from === focusId && keepsTarget(e.to, f)) impls++; continue; }
      if (NOT_A_CALLEE.has(e.kind)) { if (e.from === focusId) sites++; continue; }
      if (e.from === focusId && keepsTarget(e.to, f)) callees.add(e.to);
      if (e.to === focusId && keepsTarget(e.from, f)) callers.add(e.from);
    }
    return { callers: callers.size, callees: callees.size, impls, sites };
  }

  /** How many neighbours of `focusId` each filter that is off (or `Hide tests`, on) leaves out. */
  function hiddenByFilters(g, focusId) {
    const hidden = {};
    const map = symMap();
    const count = (id, key) => { (hidden[id] ||= new Set()).add(key); };
    const kindFilter = new Map(Object.entries(KIND_FILTERS).flatMap(([id, kinds]) => kinds.map((kind) => [kind, id])));
    for (const e of g.call_edges) {
      if (e.from !== focusId && e.to !== focusId) continue;
      const other = e.from === focusId ? e.to : e.from;
      const key = isPseudo(other) ? `${other}:${e.line}:${e.span?.[0] ?? 0}` : `${e.from === focusId ? '>' : '<'}${other}`;
      const filter = kindFilter.get(e.kind);
      if (filter && !$(filter).checked) count(filter, key);
      if (isPseudo(other)) continue;
      if ($('filter-hide-tests').checked && map.get(other)?.is_test) count('filter-hide-tests', key);
      if (!$('filter-core').checked && !map.has(other) && scopeTag(other) === 'core') count('filter-core', key);
    }
    return Object.fromEntries(Object.entries(hidden).map(([id, set]) => [id, set.size]));
  }

  /** The badges over the source and the "N hidden" notes beside the filters. */
  function renderCallMeta() {
    const g = state.graph;
    const sym = g && symMap().get(state.callSymbol);
    const hidden = sym ? hiddenByFilters(g, sym.id) : {};
    for (const id of [...Object.keys(KIND_FILTERS), 'filter-hide-tests', 'filter-core']) {
      $(`${id}-hidden`).textContent = hidden[id] ? `(${hidden[id]} hidden)` : '';
    }
    if (!sym) {
      $('call-symbol-meta').innerHTML = '';
      return { hidden, total: 0 };
    }
    const shown = focusCounts(g, sym.id, callFilters());
    const all = focusCounts(g, sym.id, ALL_SHOWN);
    const part = (n, of) => (n === of ? `${n}` : `${n} of ${of}`);
    $('call-symbol-meta').innerHTML = `
      <span class="badge blue">${esc(sym.kind)}</span>
      <span class="badge">cc ${sym.cyclomatic}</span>
      <span class="badge" data-count="fan-in" title="Functions that call or use it${shown.callers === all.callers ? '' : '; the filters hide the rest'}">fan-in ${part(shown.callers, all.callers)}</span>
      <span class="badge" data-count="fan-out" title="Functions it calls or uses${shown.callees === all.callees ? '' : '; the filters hide the rest'}">fan-out ${part(shown.callees, all.callees)}</span>
      ${sym.has_unchecked ? '<span class="badge amber">unchecked</span>' : ''}
      ${sym.returns_result ? '<span class="badge purple">fallible</span>' : ''}
      ${sym.is_entry ? '<span class="badge green">entry</span>' : ''}
      ${covOn() && symCoverage(sym) ? `<span class="badge" title="Lines of the function that ran in the tests">coverage ${covPct(symCoverage(sym))}%</span>` : ''}
    `;
    return { hidden, shown, all, total: Object.values(hidden).reduce((a, b) => a + b, 0) };
  }

  /**
   * Callers and callees of `focusId` up to `f.maxDepth` hops, by side. Each node keeps its hop
   * and its order in its column: callees in the order the calls are written, callers by package
   * and name. Calls with no symbol become one `site:` node per call site next to the focus.
   */
  function callNeighborhood(g, focusId, f) {
    const map = symMap();
    // Calls outside the scope stay (tagged), except calls into core unless asked for.
    const keep = (id) => keepsTarget(id, f);
    const incoming = new Map();
    const outgoing = new Map();
    const sites = new Map();
    for (const e of g.call_edges) {
      if (!f.allowed.has(e.kind)) continue;
      if (!incoming.has(e.to)) incoming.set(e.to, []);
      if (!outgoing.has(e.from)) outgoing.set(e.from, []);
      incoming.get(e.to).push(e);
      outgoing.get(e.from).push(e);
    }
    const callerKey = (e) => {
      const s = map.get(e.from);
      return s ? `${s.package}\u0000${shortName(s)}` : e.from;
    };
    const walk = (adj, end, side) => {
      const nodes = new Map();
      let frontier = [focusId];
      for (let depth = 1; depth <= f.maxDepth && frontier.length; depth++) {
        const next = [];
        for (const from of frontier) {
          const edges = (adj.get(from) || []).slice().sort(side === 'out'
            ? (a, b) => ((a.span?.[0] ?? 0) - (b.span?.[0] ?? 0)) || a.line - b.line
            : (a, b) => cmp(callerKey(a), callerKey(b)));
          for (const e of edges) {
            const id = e[end];
            if (side === 'out' && isPseudo(id)) {
              if (from !== focusId) continue;
              const key = `site:${e.line}:${e.span?.[0] ?? 0}:${id}`;
              if (!nodes.has(key)) nodes.set(key, { id: key, depth, parent: from, pseudo: e });
              continue;
            }
            if (id === focusId || !keep(id)) continue;
            if (nodes.has(id)) {
              // reached by a call as well as by a drop or as a value: the call names the box
              const node = nodes.get(id);
              if (node.parent === from && EDGE_KINDS[node.via]?.mark && !EDGE_KINDS[e.kind]?.mark) node.via = e.kind;
              continue;
            }
            nodes.set(id, { id, depth, parent: from, external: !map.has(id), via: e.kind });
            if (map.has(id)) next.push(id);
          }
        }
        frontier = next;
      }
      return nodes;
    };
    const callees = walk(outgoing, 'to', 'out');
    const callers = walk(incoming, 'from', 'in');
    for (const e of g.call_edges) {
      if (!f.allowed.has(e.kind)) continue;
      const to = isPseudo(e.to) ? `site:${e.line}:${e.span?.[0] ?? 0}:${e.to}` : e.to;
      // one line for the calls of an edge and one for each other way it is reached
      const style = EDGE_KINDS[e.kind]?.cls || '';
      const key = `${e.from}\u0000${to}${style ? `\u0000${style}` : ''}`;
      const site = sites.get(key) || { from: e.from, to, kind: e.kind, count: 0, lines: [], loop: false, conditional: true, closure: false };
      site.count++;
      site.lines.push(e.line);
      site.loop ||= (e.loop_depth || 0) > 0;
      site.conditional &&= !!e.conditional;
      site.closure ||= !!e.in_closure;
      sites.set(key, site);
    }
    return { callers, callees, sites, recursive: [...sites.values()].some((site) => site.from === focusId && site.to === focusId) };
  }

  function renderCallGraph() {
    const g = state.graph;
    if (!g || !state.callSymbol) return;
    const map = symMap();
    const focus = map.get(state.callSymbol);
    if (!focus) return;
    const f = callFilters();
    $('call-depth-val').textContent = String(f.maxDepth);
    const { callers, callees, sites, recursive } = callNeighborhood(g, focus.id, f);

    const PER_COLUMN = 30, ROW_H = 46, ROW_GAP = 10, COL_GAP = 70, PAD = 16, FOCUS_H = 56;
    const columns = (nodes) => {
      const cols = [];
      for (const n of nodes.values()) (cols[n.depth - 1] ||= []).push(n);
      return cols.map((col) => col || []);
    };
    const callerCols = columns(callers);
    const calleeCols = columns(callees);
    let hidden = 0;
    const visible = (col) => {
      hidden += Math.max(0, col.length - PER_COLUMN);
      return col.slice(0, PER_COLUMN);
    };
    const shownCallers = callerCols.map(visible);
    const shownCallees = calleeCols.map(visible);

    const label = (n) => {
      if (n.pseudo) return n.pseudo.to === '<indirect>' ? 'indirect call' : n.pseudo.to;
      const s = map.get(n.id);
      return s ? shortName(s) : n.id;
    };
    const allNodes = [...shownCallers.flat(), ...shownCallees.flat()];
    const longest = Math.max(shortName(focus).length, ...allNodes.map((n) => label(n).length));
    const boxW = Math.max(170, Math.min(300, Math.ceil(longest * 6.8) + 22));
    const maxChars = Math.floor((boxW - 20) / 6.8);
    const fit = (text) => (text.length > maxChars ? `…${text.slice(text.length - maxChars + 1)}` : text);

    const colCount = shownCallers.length + 1 + shownCallees.length;
    const tallest = Math.max(1, ...shownCallers.map((c) => c.length), ...shownCallees.map((c) => c.length));
    const svgW = Math.max(560, PAD * 2 + colCount * boxW + (colCount - 1) * COL_GAP);
    const svgH = Math.max(240, PAD * 2 + tallest * (ROW_H + ROW_GAP));
    const colX = (index) => PAD + index * (boxW + COL_GAP);
    const focusX = colX(shownCallers.length);
    const focusY = (svgH - FOCUS_H) / 2;

    const both = new Set([...callers.keys()].filter((id) => callees.has(id)));
    const posIn = new Map([[focus.id, { x: focusX, y: focusY, h: FOCUS_H }]]);
    const posOut = new Map([[focus.id, { x: focusX, y: focusY, h: FOCUS_H }]]);
    let nodesSvg = '';
    const drawNode = (n, x, y, side) => {
      const s = map.get(n.id);
      let cls = side;
      let sub;
      let title;
      if (n.pseudo) {
        cls += ' pseudo';
        sub = `L${n.pseudo.line} · ${n.pseudo.kind === 'derived_glue' ? 'compiler glue' : 'through a value'}`;
        title = `${label(n)} at ${n.pseudo.file}:${n.pseudo.line}`;
      } else if (!s) {
        cls += ' external';
        sub = `${scopeTag(n.id)} · outside scope`;
        title = `${n.id} (not in the ${state.scope} scope)`;
      } else {
        const how = EDGE_KINDS[n.via]?.sub;
        if (EDGE_KINDS[n.via]?.cls) cls += ` via-${EDGE_KINDS[n.via].cls}`;
        sub = how && EDGE_KINDS[n.via].mark
          ? `${how} · hop ${n.depth}`
          : `${pkgLabel(s.package)} · hop ${n.depth}${both.has(n.id) ? ' · ⟲ cycle' : ''}${sites.has(`${n.id}\u0000${n.id}`) ? ' · ↺' : ''}`;
        title = `${s.qualified}\n${s.signature}\n${s.file}:${s.start_line}${how ? `\n${how}` : ''}`;
      }
      const attrs = s ? `data-call-id="${esc(n.id)}"` : '';
      nodesSvg += `<g class="cg-node ${cls}" ${attrs} data-key="${esc(n.id)}" transform="translate(${x},${y})">`
        + `<title>${esc(title)}</title><rect width="${boxW}" height="${ROW_H}" rx="6"/>`
        + `<text class="cg-name" x="10" y="19">${esc(fit(label(n)))}</text>`
        + `<text class="cg-sub" x="10" y="35">${esc(sub)}</text></g>`;
    };
    const place = (cols, side, pos) => {
      cols.forEach((col, depthIndex) => {
        const x = side === 'caller' ? colX(shownCallers.length - 1 - depthIndex) : colX(shownCallers.length + 1 + depthIndex);
        const top = (svgH - col.length * (ROW_H + ROW_GAP) + ROW_GAP) / 2;
        col.forEach((n, i) => {
          const y = top + i * (ROW_H + ROW_GAP);
          pos.set(n.id, { x, y, h: ROW_H });
          drawNode(n, x, y, side);
        });
      });
    };
    place(shownCallers, 'caller', posIn);
    place(shownCallees, 'callee', posOut);

    let edgesSvg = '';
    const drawEdge = (site, a, b) => {
      const style = EDGE_KINDS[site.kind] || EDGE_KINDS.direct;
      // a second line between the same boxes (a call and a drop, say) runs beside the first
      const shift = style.mark && sites.has(`${site.from}\u0000${site.to}`) ? 9 : 0;
      const y1 = a.y + a.h / 2 + shift, y2 = b.y + b.h / 2 + shift;
      const written = !['impl', 'drop', 'value', 'static'].includes(style.cls);
      const cls = `cg-edge${style.cls ? ` ${style.cls}` : ''}${written && site.conditional ? ' conditional' : ''}${written && site.loop ? ' loop' : ''}`;
      const what = { impl: 'an impl of the method, which a call of it may run', drop: 'the destructor runs when a value is dropped', value: 'passed or stored as a value, not called', static: 'uses the static' }[style.cls];
      const tip = (what ? `${what}: line ${[...new Set(site.lines)].join(', ')}` : `${site.count} call site${site.count > 1 ? 's' : ''}${style.sub ? ` ${style.sub}` : ''}: line ${site.lines.join(', ')}`)
        + `${site.loop ? ' · in a loop' : ''}${site.conditional ? ' · only in a branch' : ''}${site.closure ? ' · in a closure' : ''}`;
      let d, lx, ly;
      if (b.x > a.x) {
        const x1 = a.x + boxW, x2 = b.x, mid = (x1 + x2) / 2;
        d = `M${x1},${y1} C${mid},${y1} ${mid},${y2} ${x2},${y2}`;
        lx = mid; ly = (y1 + y2) / 2 - 4;
      } else {
        // A call back to the same or an earlier column arcs around the right side.
        const side = Math.max(a.x, b.x) + boxW + 30;
        d = `M${a.x + boxW},${y1 - 6} C${side},${y1 - 14} ${side},${y2 + 14} ${b.x + boxW},${y2 + 6}`;
        lx = side - 6; ly = (y1 + y2) / 2;
      }
      const marks = `${style.mark} ${site.loop ? '↻' : ''}${written && site.count > 1 ? ` ×${site.count}` : ''}`.trim();
      edgesSvg += `<g class="${cls}" data-kind="${esc(site.kind)}"><title>${esc(tip)}</title><path d="${d}" marker-end="url(#call-arrow${style.cls ? `-${style.cls}` : ''})"/>`
        + (marks ? `<text class="cg-mark" x="${lx}" y="${ly}" text-anchor="middle">${esc(marks)}</text>` : '') + '</g>';
    };
    for (const site of sites.values()) {
      if (site.from === site.to) continue;
      const inA = posIn.get(site.from), inB = posIn.get(site.to);
      const outA = posOut.get(site.from), outB = posOut.get(site.to);
      if (outA && outB) drawEdge(site, outA, outB);
      if (inA && inB && !(outA && outB && inA === outA && inB === outB)) drawEdge(site, inA, inB);
    }

    // the same numbers as the badges over the source: the functions one hop away
    const meta = renderCallMeta();
    const counts = meta.shown;
    const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;
    const focusSub = `${plural(counts.callers, 'caller')} · ${plural(counts.callees, 'callee')}`
      + `${counts.impls ? ` · ${plural(counts.impls, 'impl')}` : ''} · cc ${focus.cyclomatic}${recursive ? ' · ↺ recursive' : ''}`;
    nodesSvg += `<g class="cg-node focus" data-call-id="${esc(focus.id)}" data-key="${esc(focus.id)}" transform="translate(${focusX},${focusY})">`
      + `<title>${esc(`${focus.qualified}\n${focus.signature}`)}</title><rect width="${boxW}" height="${FOCUS_H}" rx="8"/>`
      + `<text class="cg-name" x="10" y="22">${esc(fit(shortName(focus)))}</text>`
      + `<text class="cg-sub" x="10" y="40">${esc(focusSub)}</text></g>`;

    const notes = [];
    if (state.callNotice) notes.push(state.callNotice);
    if (hidden) notes.push(`${hidden} more nodes are hidden. Lower the depth or refocus to see them.`);
    if (meta.total) notes.push(`The filters hide ${meta.total} of this function's neighbours; each filter says how many.`);
    $('call-limit').textContent = notes.join(' ');
    const marker = (cls) => `<marker id="call-arrow${cls ? `-${cls}` : ''}" class="cg-arrow ${cls}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10z"/></marker>`;
    $('call-svg-host').innerHTML = `<svg width="${svgW}" height="${svgH}" viewBox="0 0 ${svgW} ${svgH}">`
      + `<defs>${['', 'dispatch', 'impl', 'drop', 'value', 'static'].map(marker).join('')}</defs>`
      + `${edgesSvg}${nodesSvg}</svg>`;

    const focusLines = (key) => {
      let n = callees.get(key);
      while (n && n.parent !== focus.id) n = callees.get(n.parent);
      if (!n) return [];
      return [...sites.values()].filter((site) => site.from === focus.id && site.to === n.id).flatMap((site) => site.lines);
    };
    $('call-svg-host').querySelectorAll('.cg-node').forEach((el) => {
      const id = el.dataset.callId;
      if (id && map.has(id)) activate(el, () => selectCallSymbol(id), map.get(id).qualified);
      el.addEventListener('mouseenter', () => markSourceLines('src-hover', focusLines(el.dataset.key), true));
      el.addEventListener('mouseleave', () => markSourceLines('src-hover', []));
    });
  }

  // Outline: the focus function's calls nested in its loops, branches and closures.
  function setCallView(view) {
    state.callView = view;
    try { globalThis.localStorage?.setItem('ebe-inspect:call-view', view); } catch { /* storage unavailable */ }
    document.querySelectorAll('.view-btn').forEach((b) => {
      b.classList.toggle('active', b.dataset.view === view);
      b.setAttribute('aria-pressed', String(b.dataset.view === view));
    });
    $('call-svg-host').style.display = view === 'graph' ? '' : 'none';
    $('call-legend').style.display = view === 'graph' ? '' : 'none';
    $('call-outline-host').style.display = view === 'outline' ? '' : 'none';
    if (view === 'outline') loadCallOutline();
    else renderCallGraph();
  }

  async function loadCallOutline() {
    const id = state.callSymbol;
    if (!id) return;
    if (state.callOutline?.request === `${id}\u0000${state.scope}`) {
      renderOutline();
      return;
    }
    const current = ticket('call-outline');
    $('call-outline-host').innerHTML = '<div class="empty">Loading the outline…</div>';
    try {
      const outline = await atRevision(`/api/calls?symbol=${encodeURIComponent(id)}&scope=${state.scope}`);
      if (!current() || state.callSymbol !== id) return;
      state.callOutline = { ...outline, request: `${id}\u0000${state.scope}` };
      renderOutline();
    } catch (err) {
      if (current()) $('call-outline-host').textContent = err.message;
    }
  }

  /** The outline nodes the filters keep. Regions with no kept call go; an `if` stays in front
   * of a kept `else`. `hiddenCore` counts calls into core left out by the Core calls filter. */
  function filterOutline(nodes, f, counts) {
    const map = symMap();
    const kept = [];
    for (const n of nodes) {
      if (n.kind === 'call') {
        if (!n.in_scope && !f.core && scopeTag(n.target) === 'core') { counts.hiddenCore++; continue; }
        if (!f.allowed.has(n.call_kind) || (f.hideTests && map.get(n.target)?.is_test)) { counts.hidden++; continue; }
        kept.push(n);
      } else {
        kept.push({ ...n, children: filterOutline(n.children || [], f, counts) });
      }
    }
    return kept.filter((n, i) => n.kind === 'call' || n.children.length
      || (n.kind === 'if' && kept[i + 1]?.kind === 'else' && kept[i + 1].children.length));
  }

  function outlineItem(n) {
    const line = `<button class="ol-line" data-goto="${n.line}" title="Show line ${n.line} in the source">L${n.line}</button>`;
    if (n.kind === 'call') {
      const s = symMap().get(n.target);
      const tags = [];
      if (n.call_kind === 'trait_dispatch') tags.push('<span class="badge purple" title="A call through a trait: one of its impls runs">trait</span>');
      if (n.call_kind === 'dyn_dispatch') tags.push('<span class="badge purple" title="A call through a dyn value: one of the trait\'s impls runs">dyn</span>');
      if (n.call_kind === 'extern_c') tags.push('<span class="badge amber">extern</span>');
      if (n.call_kind === 'fn_value') tags.push('<span class="badge green" title="The function is passed or stored as a value here; it is not called here">passed, not called</span>');
      if (n.call_kind === 'implicit_drop') tags.push('<span class="badge red" title="A value is dropped here, which runs this destructor">drop</span>');
      if (n.call_kind === 'static_use') tags.push('<span class="badge" title="The static is used here; its initializer runs at the first use">static</span>');
      if (!n.in_scope) tags.push(`<span class="badge">${scopeTag(n.target)}</span>`);
      const pseudo = n.call_kind === 'closure_or_dyn' || n.call_kind === 'derived_glue';
      const name = s
        ? `<button class="ol-name" data-call-id="${esc(n.target)}" title="${esc(s.qualified)}">${esc(shortName(s))}</button>`
        : `<span class="ol-name ext" title="${esc(n.target_qualified)}">${esc(n.target_qualified)}</span>`;
      return `<li class="ol-call${pseudo ? ' dim' : ''}" role="treeitem" data-line="${n.line}" data-kind="${esc(n.call_kind)}">${name}${tags.join('')}${line}</li>`;
    }
    const [icon, text, cls] = {
      loop: ['↻', n.header, 'loop'],
      if: ['?', n.cond, 'branch'],
      else: ['?', 'else', 'branch'],
      match: ['⋔', n.scrutinee, 'branch'],
      match_arm: ['→', `${n.pattern} =>`, 'branch'],
      closure: ['ƒ', n.params, 'closure'],
    }[n.kind] || ['•', n.kind, 'branch'];
    return `<li class="ol-region ol-${cls}" role="treeitem" data-line="${n.line}"><details open><summary>`
      + `<span class="ol-icon" aria-hidden="true">${icon}</span><code>${esc(text)}</code>${line}</summary>`
      + `<ul role="group">${n.children.map(outlineItem).join('')}</ul></details></li>`;
  }

  function renderOutline() {
    const o = state.callOutline;
    const host = $('call-outline-host');
    if (!o) return;
    const counts = { hiddenCore: 0, hidden: 0 };
    const nodes = filterOutline(o.nodes, callFilters(), counts);
    const more = (counts.hiddenCore
      ? `<p class="muted ol-foot">${counts.hiddenCore} calls into core (such as formatting and printing) are hidden. <button class="btn" id="ol-show-core">Show them</button></p>`
      : '')
      + (counts.hidden ? `<p class="muted ol-foot">${counts.hidden} more entries are hidden by the filters above; each filter says how many it hides.</p>` : '');
    host.innerHTML = nodes.length
      ? `<div class="ol-head"><code>${esc(o.qualified)}</code> <span class="muted">${esc(o.file)}:${o.start_line}</span></div><ul class="outline" role="tree">${nodes.map(outlineItem).join('')}</ul>${more}`
      : `<div class="empty">${esc(o.qualified)} makes no calls the current filters show.</div>${more}`;
    host.querySelectorAll('[data-call-id]').forEach((el) => activate(el, () => selectCallSymbol(el.dataset.callId), el.title));
    host.querySelectorAll('.ol-line').forEach((el) => el.addEventListener('click', (e) => {
      e.preventDefault();
      markSourceLines('src-hover', [Number(el.dataset.goto)], true);
    }));
    host.querySelectorAll('li[data-line]').forEach((el) => {
      el.addEventListener('mouseenter', (e) => { e.stopPropagation(); markSourceLines('src-hover', [Number(el.dataset.line)]); });
      el.addEventListener('mouseleave', () => markSourceLines('src-hover', []));
    });
    host.querySelector('#ol-show-core')?.addEventListener('click', () => {
      $('filter-core').checked = true;
      renderCallGraph();
      renderOutline();
    });
  }

  /**
   * Draws `text` with the lines `hlStart..=hlEnd` picked out. With `file` and coverage loaded,
   * each instrumented line is marked as run or not run, and a legend says which is which.
   */
  function renderSource(el, text, hlStart, hlEnd, slice, selectLocal, occurrences = [], file = null) {
    const lines = text.split('\n');
    const hits = file && covOn() ? state.coverage.file_lines?.[file] : null;
    const focusLines = new Set();
    const moveLines = new Set();
    const dropLines = new Set();
    if (slice) {
      for (const s of slice.focus_spans || []) for (let l = s.start_line; l <= s.end_line; l++) focusLines.add(l);
      for (const s of slice.move_spans || []) for (let l = s.start_line; l <= s.end_line; l++) moveLines.add(l);
      for (const s of slice.drop_spans || []) for (let l = s.start_line; l <= s.end_line; l++) dropLines.add(l);
    }
    const encoder = new TextEncoder();
    const localStarts = new Set(occurrences.map(([start]) => start));
    let byteOff = 0;
    const html = lines.map((line, idx) => {
      const ln = idx + 1;
      const off = byteOff;
      byteOff += encoder.encode(line).length + 1;
      let cls = 'src-line';
      if (slice && ln >= hlStart && ln <= hlEnd) {
        if (dropLines.has(ln)) cls += ' slice-drop';
        else if (moveLines.has(ln)) cls += ' slice-move';
        else if (focusLines.has(ln)) cls += ' slice-focus';
        else cls += ' dim';
      } else if (hlStart && ln >= hlStart && ln <= hlEnd) {
        cls += ' hl';
      }
      let content = esc(line);
      if (selectLocal && ln >= hlStart && ln <= hlEnd) {
        let cursor = 0;
        content = '';
        for (const match of line.matchAll(/[_\p{ID_Start}][_\p{ID_Continue}]*/gu)) {
          const offset = off + encoder.encode(line.slice(0, match.index)).length;
          if (!localStarts.has(offset)) continue;
          content += esc(line.slice(cursor, match.index));
          content += `<button class="source-token" aria-label="Slice ${esc(match[0])} on line ${ln}" data-offset="${offset}">${esc(match[0])}</button>`;
          cursor = match.index + match[0].length;
        }
        content += esc(line.slice(cursor));
      }
      let gutter = '';
      if (hits && Object.hasOwn(hits, ln)) {
        cls += hits[ln] > 0 ? ' cov-hit' : ' cov-miss';
        gutter = ` title="${hits[ln] > 0 ? `ran ${hits[ln]} time${hits[ln] === 1 ? '' : 's'} in the tests` : 'did not run in the tests'}"`;
      }
      return `<div class="${cls}" data-line="${ln}"><span class="src-ln"${gutter}>${ln}</span><span>${content}</span></div>`;
    }).join('');
    el.innerHTML = (hits ? `<div class="src-legend">${COV_LEGEND}</div>` : '') + html;
    el.querySelectorAll('.source-token').forEach((token) => {
      token.addEventListener('click', () => selectLocal(Number(token.dataset.offset)));
    });
    const target = el.querySelector(`[data-line="${hlStart}"]`);
    if (target) target.scrollIntoView({ block: 'center' });
  }

  // --- 3. Types & Traits --------------------------------------------------------------------
  function renderTypes() {
    const g = state.graph;
    if (!g) return;
    const q = $('type-filter').value.trim().toLowerCase();
    const onlyDrop = $('type-only-drop').checked;
    const onlyCopy = $('type-only-copy').checked;
    const onlyReflect = $('type-only-reflect').checked;

    const types = g.symbols.filter((s) => {
      if (s.kind !== 'struct' && s.kind !== 'enum' && s.kind !== 'trait') return false;
      if (q && !s.qualified.toLowerCase().includes(q)) return false;
      if (onlyDrop && !s.needs_drop) return false;
      if (onlyCopy && !s.is_copy) return false;
      if (onlyReflect && !s.is_reflect) return false;
      return true;
    });

    $('types-list').innerHTML = `<div class="card-header"><h3>Types &amp; Traits (${types.length})</h3></div>` +
      types.map((t) => `<div style="padding:7px 0;border-bottom:1px solid var(--border)">
        <div><strong><code>${esc(t.qualified)}</code></strong> <span class="badge">${esc(t.kind)}</span>
        ${t.is_copy ? '<span class="badge green">#[copy]</span>' : ''}
        ${t.needs_drop ? '<span class="badge amber">needs_drop</span>' : ''}
        ${t.is_reflect ? '<span class="badge purple">#[reflect]</span>' : ''}</div>
        <div class="muted">${esc(t.file)}:${t.start_line} · ${esc(t.signature)}</div>
      </div>`).join('');

    // types with relations first, so that the limit leaves out lone ones
    const shownKinds = { field_contains: 'contains', variant_contains: 'contains', trait_impl: 'implements' };
    const typeIds = new Set(types.map((t) => t.id));
    const related = new Set();
    for (const e of g.type_edges) {
      if (shownKinds[e.kind] && typeIds.has(e.from) && typeIds.has(e.to)) { related.add(e.from); related.add(e.to); }
    }
    const TYPE_LIMIT = 60;
    const visible = [...types.filter((t) => related.has(t.id)), ...types.filter((t) => !related.has(t.id))].slice(0, TYPE_LIMIT);
    const idSet = new Set(visible.map((t) => t.id));
    const boxW = 190, boxH = 44;
    const edges = [];
    const seen = new Set();
    for (const e of g.type_edges) {
      const kind = shownKinds[e.kind];
      if (!kind || !idSet.has(e.from) || !idSet.has(e.to)) continue;
      const key = `${e.from}\u0000${e.to}\u0000${kind}`;
      if (seen.has(key)) { edges.find((x) => x.key === key).labels.push(e.label); continue; }
      seen.add(key);
      edges.push({ from: e.from, to: e.to, kind, key, labels: [e.label] });
    }
    const layout = layeredLayout(visible.map((t) => ({ id: t.id, w: boxW, h: boxH })), edges, { maxRow: 6 });
    state.typesLayout = layout;
    const byId = new Map(visible.map((t) => [t.id, t]));
    let svg = '';
    const edgeTip = (e) => (e.kind === 'implements'
      ? `${byId.get(e.from).name} implements ${byId.get(e.to).name}`
      : `${byId.get(e.from).name} contains ${byId.get(e.to).name} (${e.labels.join(', ')})`);
    for (const route of layout.routes) {
      const e = route.edge;
      svg += `<g class="rel-edge ${e.kind}" data-from="${esc(e.from)}" data-to="${esc(e.to)}"><title>${esc(edgeTip(e))}</title>`
        + `<path d="${routePath(route.points)}" marker-end="url(#rel-arrow-${e.kind})"/></g>`;
    }
    for (const e of layout.loops) {
      const b = layout.pos.get(e.from);
      svg += `<g class="rel-edge ${e.kind}"><title>${esc(edgeTip(e))}</title>`
        + `<path d="${loopPath(b)}" marker-end="url(#rel-arrow-${e.kind})"/></g>`;
    }
    for (const t of visible) {
      const { x, y } = layout.pos.get(t.id);
      const stroke = t.kind === 'trait' ? '#bc8cff' : t.needs_drop ? '#d29922' : '#30363d';
      svg += `<g class="node-box" data-type="${esc(t.id)}"><title>${esc(`${t.qualified}\n${t.signature}`)}</title><rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="6" fill="#161b22" stroke="${stroke}" stroke-width="1.4"/>
        <text x="${x+8}" y="${y+18}" fill="#e6edf3" font-size="11" font-family="ui-monospace,monospace">${esc(t.name.slice(0, 24))}</text>
        <text x="${x+8}" y="${y+34}" fill="#8b949e" font-size="10">${esc(t.kind)}${t.is_copy ? ' · copy' : ''}${t.needs_drop ? ' · drop' : ''}</text></g>`;
    }
    $('type-limit').textContent = types.length > visible.length ? `Diagram shows ${visible.length} of ${types.length}, those with relations first. Filter to see specific types.` : '';
    $('types-svg-host').innerHTML = `<svg width="${layout.width}" height="${Math.max(220, layout.height)}" viewBox="0 0 ${layout.width} ${Math.max(220, layout.height)}">
      <defs>${relMarker('implements')}${relMarker('contains')}</defs>${svg}</svg>`;
  }

  const relMarker = (kind) => `<marker id="rel-arrow-${kind}" class="rel-arrow ${kind}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10z"/></marker>`;

  // --- Layered diagrams ---------------------------------------------------------------------
  /**
   * Places boxes in rows so that every edge runs from a row to a lower one and passes other
   * rows in a lane of its own: no line crosses a box it does not start or end at.
   *
   * `nodes` are `{ id, w, h }`; `edges` are `{ from, to }` and may form cycles (the edges that
   * close one are drawn upwards). Returns `pos` (id to `{ x, y, w, h }`), `routes`
   * (`{ edge, points, up }`, the points from the edge's start to its end), `loops` (edges
   * from a box to itself), `width` and `height`. Boxes with no edge go in rows at the bottom.
   */
  function layeredLayout(nodes, edges, { gapX = 30, gapY = 46, pad = 20, lane = 16, maxRow = Infinity } = {}) {
    const ids = new Set(nodes.map((n) => n.id));
    const loops = edges.filter((e) => e.from === e.to && ids.has(e.from));
    const real = edges.filter((e) => e.from !== e.to && ids.has(e.from) && ids.has(e.to));
    const out = new Map(nodes.map((n) => [n.id, []]));
    for (const e of real) out.get(e.from).push(e);
    // edges that close a cycle, found depth-first in the order the nodes are given
    const up = new Set();
    const mark = new Map();
    for (const n of nodes) {
      if (mark.has(n.id)) continue;
      const stack = [[n.id, 0]];
      mark.set(n.id, 1);
      while (stack.length) {
        const top = stack[stack.length - 1];
        const e = out.get(top[0])[top[1]++];
        if (!e) { mark.set(top[0], 2); stack.pop(); continue; }
        if (mark.get(e.to) === 1) up.add(e);
        else if (!mark.has(e.to)) { mark.set(e.to, 1); stack.push([e.to, 0]); }
      }
    }
    const links = real.map((e) => (up.has(e) ? { a: e.to, b: e.from, edge: e, up: true } : { a: e.from, b: e.to, edge: e, up: false }));
    // each node one row below the lowest node that leads to it
    const row = new Map(nodes.map((n) => [n.id, 0]));
    const waiting = new Map(nodes.map((n) => [n.id, 0]));
    const below = new Map(nodes.map((n) => [n.id, []]));
    for (const l of links) { waiting.set(l.b, waiting.get(l.b) + 1); below.get(l.a).push(l); }
    const ready = nodes.filter((n) => !waiting.get(n.id)).map((n) => n.id);
    for (let i = 0; i < ready.length; i++) {
      for (const l of below.get(ready[i])) {
        row.set(l.b, Math.max(row.get(l.b), row.get(ready[i]) + 1));
        waiting.set(l.b, waiting.get(l.b) - 1);
        if (!waiting.get(l.b)) ready.push(l.b);
      }
    }
    const linked = new Set(links.flatMap((l) => [l.a, l.b]));
    // rows of at most `maxRow` boxes: a fuller row is split, and the rows after it move down
    let rows = [];
    for (const n of nodes) if (linked.has(n.id)) (rows[row.get(n.id)] ||= []).push({ id: n.id, w: n.w, h: n.h });
    rows = rows.filter(Boolean).flatMap((r) => {
      const parts = [];
      for (let i = 0; i < r.length; i += maxRow) parts.push(r.slice(i, i + maxRow));
      return parts;
    });
    rows.forEach((r, i) => r.forEach((item) => row.set(item.id, i)));
    // an edge that passes rows takes a lane in each; edges of one kind to the same box share
    // the lane, so that a box many lead to does not widen every row above it
    const lanes = new Map();
    const chains = links.map((l) => {
      const chain = [];
      for (let r = row.get(l.a) + 1; r < row.get(l.b); r++) {
        const key = `${r}\u0000${l.up ? `a${l.a}` : `b${l.b}`}\u0000${l.edge.kind ?? ''}`;
        let slot = lanes.get(key);
        if (!slot) {
          slot = { lane: true, w: lane, h: 0 };
          lanes.set(key, slot);
          rows[r].push(slot);
        }
        chain.push(slot);
      }
      return chain;
    });
    // order each row by where its neighbours are, a few times down and up
    const neighbours = new Map();
    const tie = (a, b) => { (neighbours.get(a) || neighbours.set(a, []).get(a)).push(b); (neighbours.get(b) || neighbours.set(b, []).get(b)).push(a); };
    const item = new Map(rows.flat().filter((it) => !it.lane).map((it) => [it.id, it]));
    links.forEach((l, i) => {
      const path = [item.get(l.a), ...chains[i], item.get(l.b)];
      for (let k = 1; k < path.length; k++) tie(path[k - 1], path[k]);
    });
    const rowOf = new Map();
    rows.forEach((r, i) => r.forEach((it, k) => { rowOf.set(it, i); it.order = k; }));
    const sweep = (r, other) => {
      for (const it of rows[r]) {
        const near = (neighbours.get(it) || []).filter((n) => rowOf.get(n) === other);
        it.bary = near.length ? near.reduce((acc, n) => acc + n.order, 0) / near.length : it.order;
      }
      rows[r].sort((a, b) => a.bary - b.bary || a.order - b.order);
      rows[r].forEach((it, k) => { it.order = k; });
    };
    for (let pass = 0; pass < 4; pass++) {
      for (let r = 1; r < rows.length; r++) sweep(r, r - 1);
      for (let r = rows.length - 2; r >= 0; r--) sweep(r, r + 1);
    }
    // boxes with no edge: rows of their own under the rest
    const lone = nodes.filter((n) => !linked.has(n.id)).map((n) => ({ id: n.id, w: n.w, h: n.h }));
    const perRow = Number.isFinite(maxRow) ? maxRow : 4;
    for (let i = 0; i < lone.length; i += perRow) rows.push(lone.slice(i, i + perRow));

    const rowW = (r) => r.reduce((acc, it) => acc + it.w, 0) + Math.max(0, r.length - 1) * gapX;
    const width = Math.max(560, pad * 2 + Math.max(0, ...rows.map(rowW)));
    const pos = new Map();
    let y = pad;
    for (const r of rows) {
      const height = Math.max(0, ...r.map((it) => it.h));
      let x = (width - rowW(r)) / 2;
      for (const it of r) {
        it.x = x; it.y = y; it.bottom = y + height;
        if (!it.lane) pos.set(it.id, { x, y, w: it.w, h: it.h, bottom: y + height });
        x += it.w + gapX;
      }
      y += height + gapY;
    }
    const height = y - gapY + pad;
    // where each edge leaves and enters a box: spread along its side, in the order of the other ends
    const ports = (side) => {
      const at = new Map();
      links.forEach((l, i) => {
        const box = side === 'out' ? l.a : l.b;
        const next = side === 'out' ? (chains[i][0] || item.get(l.b)) : (chains[i][chains[i].length - 1] || item.get(l.a));
        (at.get(box) || at.set(box, []).get(box)).push({ i, x: next.x + next.w / 2 });
      });
      const xs = new Map();
      for (const [box, list] of at) {
        const b = pos.get(box);
        list.sort((p, q) => p.x - q.x).forEach((p, k) => xs.set(p.i, b.x + (b.w * (k + 1)) / (list.length + 1)));
      }
      return xs;
    };
    const outX = ports('out'), inX = ports('in');
    const routes = links.map((l, i) => {
      const a = pos.get(l.a), b = pos.get(l.b);
      // down the row's height first, so the curve to the next row stays between the rows
      const points = [[outX.get(i), a.y + a.h], [outX.get(i), a.bottom]];
      for (const slot of chains[i]) points.push([slot.x + slot.w / 2, slot.y], [slot.x + slot.w / 2, slot.bottom]);
      points.push([inX.get(i), b.y]);
      return { edge: l.edge, up: l.up, points: l.up ? points.reverse() : points };
    });
    return { pos, routes, loops, width, height };
  }

  /** The SVG path through the points of a route: straight down a row, curved between rows. */
  function routePath(points) {
    let d = `M${points[0][0].toFixed(1)},${points[0][1].toFixed(1)}`;
    for (let i = 1; i < points.length; i++) {
      const [x0, y0] = points[i - 1], [x1, y1] = points[i];
      if (x0 === x1) d += ` L${x1.toFixed(1)},${y1.toFixed(1)}`;
      else {
        const mid = ((y0 + y1) / 2).toFixed(1);
        d += ` C${x0.toFixed(1)},${mid} ${x1.toFixed(1)},${mid} ${x1.toFixed(1)},${y1.toFixed(1)}`;
      }
    }
    return d;
  }

  /** A small arc at the right side of a box, for an edge from the box to itself. */
  function loopPath(b) {
    const x = b.x + b.w;
    return `M${x},${b.y + b.h * 0.3} C${x + 22},${b.y + b.h * 0.1} ${x + 22},${b.y + b.h * 0.9} ${x},${b.y + b.h * 0.7}`;
  }

  // --- 4. Semantic Diff ---------------------------------------------------------------------
  function clear(ids) {
    for (const id of ids) $(id).replaceChildren();
  }

  function setDiffError(message) {
    const box = $('diff-error');
    const text = message == null ? '' : String(message);
    box.textContent = text;
    box.hidden = !text;
  }

  function setDiffButton(busy) {
    const button = $('diff-run-btn');
    button.disabled = busy;
    button.textContent = busy ? 'Computing…' : 'Compute Semantic Diff';
  }

  function showDiffStage(stage) {
    $('diff-status').textContent = stage;
    if (!state.diffLoading) return;
    const host = $('diff-changes-wrap');
    const currentStage = host.querySelector?.('.diff-loading .stage');
    if (currentStage) currentStage.textContent = stage;
    else host.innerHTML = `<div class="diff-loading"><span class="stage">${esc(stage)}</span></div>`;
  }

  function beginDiff(stage) {
    state.diffLoading = true;
    setDiffButton(true);
    setDiffError('');
    $('diff-status').textContent = stage;
    $('diff-changes-wrap').innerHTML = `<div class="diff-loading"><span class="stage">${esc(stage)}</span></div>`;
  }

  function failDiff(message) {
    state.diff = null;
    state.diffLoading = false;
    setDiffButton(false);
    $('diff-status').textContent = 'Diff failed.';
    $('diff-changes-wrap').innerHTML = '';
    setDiffError(message || 'The diff could not be computed.');
  }

  function diffPollDelay(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function startDiffJob(baseRef, runId, current) {
    const res = await fetch(`/api/diff?base=${encodeURIComponent(baseRef)}&scope=${encodeURIComponent(state.scope)}`, {
      method: 'POST',
      headers: { 'X-Ebe-Inspect': '1' },
    });
    if (!res.ok) throw await responseError(res);
    const payload = await res.json();
    if (res.status !== 202) return payload;
    const generation = payload.generation;
    for (;;) {
      if (runId !== diffRunId || !current()) return null;
      const statusRes = await fetch(`/api/diff/status?generation=${encodeURIComponent(generation)}`);
      if (statusRes.status === 202) {
        const status = await statusRes.json();
        if (runId !== diffRunId || !current()) return null;
        if (status.stage) showDiffStage(status.stage);
        await diffPollDelay(150);
        continue;
      }
      if (!statusRes.ok) throw await responseError(statusRes);
      return await statusRes.json();
    }
  }

  async function loadDiff(baseRef) {
    const requested = String(baseRef ?? '').trim() || 'HEAD~1';
    state.diffRef = requested;
    diffRunId++;
    const runId = diffRunId;
    const current = ticket('diff');
    state.diff = null;
    clear(['diff-stats', 'diff-blast-wrap', 'diff-clusters', 'diff-source']);
    beginDiff(`Computing diff against ${requested}…`);
    try {
      if (currentGraphLoad) await currentGraphLoad;
      if (runId !== diffRunId || !current()) return;
      if (!state.graph) {
        throw new Error(state.graphError ? `The workspace graph is unavailable: ${state.graphError}` : 'The workspace graph is not ready yet.');
      }
      const diff = await startDiffJob(requested, runId, current);
      if (!diff || runId !== diffRunId || !current()) return;
      if (diff.head_revision !== state.revision) throw new Error('The saved revision changed. Run the diff again.');
      state.diff = diff;
      const review = JSON.stringify([diff.base_commit, diff.head_revision, diff.scope, diff.symbol_changes]);
      if (state.reviewKey !== review) state.reviewedClusters.clear();
      state.reviewKey = review;
      const commit = diff.base_commit ? String(diff.base_commit).slice(0, 12) : diff.base_ref || 'base';
      $('diff-status').textContent = `${diff.base_ref} (${commit}) → saved revision ${diff.head_revision}. Impact follows direct calls and calls through traits · ${diff.unresolved_calls} indirect call sites (closures, function pointers) across both snapshots are not followed.`;
      renderDiff();
    } catch (err) {
      if (runId === diffRunId && current()) failDiff(err.message);
    } finally {
      if (runId === diffRunId) {
        state.diffLoading = false;
        setDiffButton(false);
      }
    }
  }

  /**
   * The lines of `a` and `b` side by side: rows of `{ left, right, changed }`, where `left`
   * and `right` are indices into `a` and `b`, or null where a side has no line.
   */
  function diffLines(a, b) {
    let head = 0;
    while (head < a.length && head < b.length && a[head] === b[head]) head++;
    let tail = 0;
    while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
    const n = a.length - head - tail, m = b.length - head - tail;
    const ops = [];
    for (let i = 0; i < head; i++) ops.push(['same', i, i]);
    if (n * m > 4e6) {
      // too long to align line by line: everything between the equal ends is shown as changed
      for (let i = 0; i < n; i++) ops.push(['del', head + i, null]);
      for (let j = 0; j < m; j++) ops.push(['add', null, head + j]);
    } else {
      // longest common subsequence of the middle
      const lcs = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
      for (let i = n - 1; i >= 0; i--) {
        for (let j = m - 1; j >= 0; j--) {
          lcs[i][j] = a[head + i] === b[head + j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
        }
      }
      let i = 0, j = 0;
      while (i < n || j < m) {
        if (i < n && j < m && a[head + i] === b[head + j]) ops.push(['same', head + i++, head + j++]);
        else if (j < m && (i === n || lcs[i][j + 1] >= lcs[i + 1][j])) ops.push(['add', null, head + j++]);
        else ops.push(['del', head + i++, null]);
      }
    }
    for (let k = 0; k < tail; k++) ops.push(['same', a.length - tail + k, b.length - tail + k]);
    // a run of removed and added lines becomes rows that pair them, the old beside the new
    const rows = [];
    for (let k = 0; k < ops.length;) {
      if (ops[k][0] === 'same') { rows.push({ left: ops[k][1], right: ops[k][2], changed: false }); k++; continue; }
      const dels = [], adds = [];
      while (k < ops.length && ops[k][0] !== 'same') { (ops[k][0] === 'del' ? dels : adds).push(ops[k][0] === 'del' ? ops[k][1] : ops[k][2]); k++; }
      for (let r = 0; r < Math.max(dels.length, adds.length); r++) rows.push({ left: dels[r] ?? null, right: adds[r] ?? null, changed: true });
    }
    return rows;
  }

  /** Why the diff counts `change` as changed, as far as the diff knows. */
  function changeReasons(change, differing) {
    const reasons = [];
    if (change.old_signature && change.new_signature && change.old_signature !== change.new_signature) {
      reasons.push(`Signature: <code>${esc(change.old_signature)}</code> → <code>${esc(change.new_signature)}</code>`);
    }
    if (change.added_calls?.length) reasons.push(`Now calls or uses ${change.added_calls.map((c) => `<code>${esc(c)}</code>`).join(', ')}`);
    if (change.removed_calls?.length) reasons.push(`No longer calls or uses ${change.removed_calls.map((c) => `<code>${esc(c)}</code>`).join(', ')}`);
    if (change.complexity_delta && change.change !== 'added' && change.change !== 'removed') {
      reasons.push(`Complexity ${change.complexity_delta > 0 ? '+' : ''}${change.complexity_delta}`);
    }
    if (change.added_unchecked) reasons.push('Adds unchecked code');
    if (differing === 0 && (change.change === 'behavior_changed' || change.change === 'signature_changed')) {
      reasons.push('The text of the declaration is the same on both sides: what it compiles to changed because something it refers to did (a type, a constant, the signature of a callee)');
    }
    return reasons;
  }

  /** Shows what changed in `change`: the declaration at the base beside the working tree's. */
  async function openChange(change, diff) {
    if (!change) return;
    const current = ticket('diff-source');
    const host = $('diff-source');
    const commit = diff.base_commit || '';
    // a diff made by an older server has no ranges: the line it names, on the side it is from
    const only = { file: change.file, start_line: change.line, end_line: change.line };
    const base = change.base || (change.change === 'removed' ? only : null);
    const head = change.head || (change.change !== 'removed' && !change.base ? only : null);
    state.diffChange = change.id;
    host.innerHTML = `<p class="muted">Loading ${esc(change.qualified)}…</p>`;
    try {
      const [baseText, headText] = await Promise.all([
        base ? api(`/api/source?file=${encodeURIComponent(base.file)}&base_commit=${encodeURIComponent(commit)}`).then((r) => r.contents) : null,
        head ? getSource(head.file) : null,
      ]);
      if (!current() || state.diff !== diff) return;
      const cut = (text, range) => (text === null ? [] : text.split('\n').slice(range.start_line - 1, range.end_line));
      const a = cut(baseText, base), b = cut(headText, head);
      const rows = base && head ? diffLines(a, b)
        : base ? a.map((_, i) => ({ left: i, right: null, changed: true }))
        : b.map((_, i) => ({ left: null, right: i, changed: true }));
      const differing = rows.filter((r) => r.changed).length;
      const hits = head && covOn() ? state.coverage.file_lines?.[head.file] : null;
      const cell = (lines, index, range, side) => {
        if (index === null) return '<td class="diff-ln"></td><td class="diff-none"></td>';
        const ln = range.start_line + index;
        let cov = '';
        if (side === 'head' && hits && Object.hasOwn(hits, ln)) cov = hits[ln] > 0 ? ' cov-hit' : ' cov-miss';
        return `<td class="diff-ln${cov}">${ln}</td><td class="diff-text" data-side="${side}" data-line="${ln}">${esc(lines[index])}</td>`;
      };
      const body = rows.map((r) => `<tr class="${r.changed ? 'diff-changed' : ''}${r.changed && r.left !== null ? ' has-del' : ''}${r.changed && r.right !== null ? ' has-add' : ''}">`
        + `${cell(a, r.left, base, 'base')}${cell(b, r.right, head, 'head')}</tr>`).join('');
      const where = (range) => `${esc(range.file)}:${range.start_line}–${range.end_line}`;
      const reasons = changeReasons(change, base && head ? differing : null);
      const inGraph = symMap().has(change.id);
      host.innerHTML = `<div class="card-header" style="margin-top:16px"><h3><code>${esc(change.qualified)}</code> <span class="badge">${esc(change.change)}</span></h3>`
        + `<div class="links">${inGraph ? '<button type="button" class="btn" id="diff-open-call">Open in Call Explorer</button>' : ''}${head ? editorLinks(head.file, head.start_line) : ''}</div></div>`
        + `<p class="muted">${base && head ? `${differing} of ${rows.length} lines differ.` : base ? 'Removed: the working tree does not have it.' : 'Added: the base does not have it.'}`
        + `${hits ? ` ${COV_LEGEND}` : ''}</p>`
        + (reasons.length ? `<ul class="diff-reasons">${reasons.map((r) => `<li>${r}</li>`).join('')}</ul>` : '')
        + `<div class="diff-wrap"><table class="diff-table"><colgroup><col class="ln"/><col/><col class="ln"/><col/></colgroup><thead><tr>`
        + `<th colspan="2">${base ? `Base ${esc(commit.slice(0, 12))} · ${where(base)}` : `Not in base ${esc(commit.slice(0, 12))}`}</th>`
        + `<th colspan="2">${head ? `Working tree · ${where(head)}` : 'Not in the working tree'}</th>`
        + `</tr></thead><tbody>${body}</tbody></table></div>`;
      if (inGraph) $('diff-open-call').addEventListener('click', () => { selectCallSymbol(change.id); switchTab('calls'); });
      host.scrollIntoView?.({ block: 'nearest' });
    } catch (err) {
      if (current() && state.diff === diff) host.textContent = err.message;
    }
  }

  function renderDiff() {
    const d = state.diff;
    if (!d) return;
    const showCosmetic = $('diff-show-cosmetic').checked;
    const visible = d.symbol_changes.filter((c) => showCosmetic || c.change !== 'cosmetic_only');
    $('diff-stats').innerHTML = `
      <div class="stat"><div class="k">Symbol Changes</div><div class="v">${d.symbol_changes.length - d.cosmetic_collapsed}</div></div>
      <div class="stat"><div class="k">Cosmetic Collapsed</div><div class="v">${d.cosmetic_collapsed}</div></div>
      <div class="stat"><div class="k">Blast Radius</div><div class="v">${d.blast_radius.length}</div></div>
      <div class="stat"><div class="k">+Pkg Edges</div><div class="v">${d.new_package_edges.length}</div></div>
      <div class="stat ${d.new_violations.length ? 'danger' : 'ok'}"><div class="k">New Violations</div><div class="v">${d.new_violations.length}</div></div>
    `;
    const color = { added: 'green', removed: 'red', signature_changed: 'purple', behavior_changed: 'amber', cosmetic_only: '' };
    $('diff-changes-wrap').innerHTML = `<p class="muted">Click a symbol to see its text at the base beside the working tree's.</p><table><thead><tr><th>Change</th><th>Symbol</th><th>CC Δ</th><th>Calls Δ</th><th>Location</th></tr></thead><tbody>` +
      visible.map((c) => `<tr class="clickable" data-sym="${esc(c.id)}">
        <td><span class="badge ${color[c.change] || ''}">${esc(c.change)}</span></td>
        <td><code>${esc(c.qualified)}</code>${c.added_unchecked ? ' <span class="badge red">+unchecked</span>' : ''}</td>
        <td>${c.complexity_delta > 0 ? '+' + c.complexity_delta : c.complexity_delta}</td>
        <td>+${c.added_calls.length} / -${c.removed_calls.length}</td>
        <td class="muted">${esc(c.file)}:${c.line}</td>
      </tr>`).join('') + `</tbody></table>`;
    $('diff-changes-wrap').querySelectorAll('[data-sym]').forEach((tr) => {
      activate(tr, () => openChange(visible.find((change) => change.id === tr.dataset.sym), d));
    });

    $('diff-blast-wrap').innerHTML = d.blast_radius.length
      ? `<table><thead><tr><th>Hop</th><th>Caller</th><th>Via</th><th>Location</th></tr></thead><tbody>` +
        d.blast_radius.map((b) => `<tr class="clickable" data-sym="${esc(b.symbol_id)}">
          <td>${b.distance}</td><td><code>${esc(b.qualified)}</code></td>
          <td class="muted">${esc(b.via.join(' ← '))} · ${esc(b.via_revision)}</td><td class="muted">${esc(b.file)}:${b.line}</td>
        </tr>`).join('') + `</tbody></table>`
      : `<div class="empty">No unchanged callers found through resolved static calls.</div>`;
    $('diff-blast-wrap').querySelectorAll('[data-sym]').forEach((row) => {
      activate(row, () => { selectCallSymbol(row.dataset.sym); switchTab('calls'); });
    });

    $('diff-clusters').innerHTML = d.review_clusters.length
      ? d.review_clusters.map((cl, i) => {
          const key = JSON.stringify(cl.symbols);
          const done = state.reviewedClusters.has(key);
          return `<div class="cluster-card ${done ? 'done' : ''}">
            <div class="cluster-head">
              <input type="checkbox" aria-label="Mark ${esc(cl.title)} reviewed" data-cluster="${esc(key)}" ${done ? 'checked' : ''} />
              <span>#${i + 1} ${esc(cl.title)}</span>
              <span class="pill">blast ${cl.blast_radius_count}</span>
            </div>
            <ul class="cluster-syms">${cl.symbols.map((s) => `<li data-sym="${esc(s)}">${esc(s)}</li>`).join('')}</ul>
          </div>`;
        }).join('')
      : `<div class="empty">No semantic changes detected.</div>`;

    $('diff-clusters').querySelectorAll('[data-cluster]').forEach((cb) => {
      cb.addEventListener('change', () => {
        if (cb.checked) state.reviewedClusters.add(cb.dataset.cluster);
        else state.reviewedClusters.delete(cb.dataset.cluster);
        cb.closest('.cluster-card').classList.toggle('done', cb.checked);
      });
    });
    $('diff-clusters').querySelectorAll('[data-sym]').forEach((li) => {
      activate(li, () => openChange(d.symbol_changes.find((change) => change.id === li.dataset.sym), d));
    });
  }

  // --- 5. Flow, Ownership, Focus Slice & Error Flow -----------------------------------------
  async function loadFlow(symbol) {
    if (!symbol) return;
    const current = ticket('flow');
    ticket('slice');
    setPickerValue($('flow-symbol-input'), symMap().get(symbol), symbol);
    state.flow = null;
    state.slice = null;
    state.cfgExpanded.clear();
    clear(['cfg-svg-host', 'ownership-wrap', 'flow-source-view', 'flow-locals']);
    $('flow-source-title').textContent = 'Source';
    $('slice-status').textContent = 'Select a local in the source or use a local chip';
    try {
      const flow = await atRevision(`/api/flow?symbol=${encodeURIComponent(symbol)}`);
      if (!current()) return;
      state.flow = flow;
      renderFlow();
    } catch (err) {
      if (current()) $('cfg-svg-host').textContent = err.message;
    }
  }

  async function renderFlow() {
    const f = state.flow;
    if (!f) return;
    const current = ticket('flow-source');
    renderCfg();

    // Ownership timeline
    const oColor = { created: 'green', mutated: 'blue', cloned: 'purple', moved: 'amber', dropped: 'red' };
    $('ownership-wrap').innerHTML = f.ownership.length
      ? `<table><thead><tr><th>Line</th><th>Block</th><th>Event</th><th>Local</th><th>Type</th></tr></thead><tbody>` +
        f.ownership.map((ev) => `<tr><td>L${ev.line}</td><td>bb${ev.block}</td><td><span class="badge ${oColor[ev.kind] || ''}">${esc(ev.kind)}</span></td><td><code>${esc(ev.name)}</code></td><td class="muted">${esc(ev.ty)}</td></tr>`).join('') +
        `</tbody></table>`
      : `<div class="empty">No ownership events recorded.</div>`;

    // Local variable chips for one-click slicing
    const namedLocals = f.locals.filter((l) => !l.name.startsWith('_') && l.name !== 'return' && l.span[1] > l.span[0]);
    $('flow-locals').innerHTML = namedLocals.map((l) =>
      `<button class="chip ${state.slice?.target_local === l.index ? 'active' : ''}" data-offset="${l.span[0]}">${esc(l.name)}: ${esc(l.ty)}${l.needs_drop ? ' · drop' : ''}</button>`
    ).join('');
    $('flow-locals').querySelectorAll('.chip').forEach((btn) => {
      btn.addEventListener('click', () => runSlice(f.file, Number(btn.dataset.offset)));
    });

    $('flow-source-title').textContent = `${f.qualified} (${f.file}:${f.start_line})`;
    try {
      const text = await getSource(f.file);
      if (!current() || state.flow !== f) return;
      renderSource($('flow-source-view'), text, f.start_line, f.end_line, state.slice,
        (offset) => runSlice(f.file, offset), f.local_occurrences, f.file);
    } catch (err) {
      if (current() && state.flow === f) $('flow-source-view').textContent = err.message;
    }
  }

  const CFG_STMTS = 4;
  const CFG_W = 264;
  const cfgClip = (text) => (text.length > 38 ? `${text.slice(0, 37)}…` : text);

  /** The lines of a block's box: its statements (the first few unless it is expanded) and how it ends. */
  function cfgBlockLines(b) {
    const expanded = state.cfgExpanded.has(b.id);
    const all = b.summary || [];
    const shown = expanded || all.length <= CFG_STMTS ? all : all.slice(0, CFG_STMTS - 1);
    return { shown, hidden: all.length - shown.length, expandable: all.length > CFG_STMTS, expanded };
  }

  /** The control-flow graph in rows that follow the flow: branches side by side, loops back up a lane. */
  function renderCfg() {
    const f = state.flow;
    if (!f) return;
    const sliceBlocks = new Set(state.slice?.blocks || []);
    const lines = new Map(f.blocks.map((b) => [b.id, cfgBlockLines(b)]));
    const boxH = (b) => 12 + 16 * (2 + lines.get(b.id).shown.length + (lines.get(b.id).hidden ? 1 : 0));
    const layout = layeredLayout(f.blocks.map((b) => ({ id: b.id, w: CFG_W, h: boxH(b) })), f.edges, { gapX: 34, gapY: 40 });
    state.cfgLayout = layout;

    let edgesSvg = '';
    for (const route of layout.routes) {
      const e = route.edge;
      const [lx, ly] = route.points[0];
      const label = e.kind === 'branch_true' || e.kind === 'branch_false' || e.kind === 'switch_case' ? e.label : '';
      edgesSvg += `<g class="cfg-edge ${esc(e.kind)}" data-from="${e.from}" data-to="${e.to}"><title>${esc(`bb${e.from} → bb${e.to}${e.label ? ` (${e.label})` : ''}`)}</title>`
        + `<path d="${routePath(route.points)}" marker-end="url(#cfg-arrow-${esc(e.kind)})"/>`
        + (label ? `<text class="cfg-edge-label" x="${lx + 4}" y="${ly + (route.up ? -4 : 12)}">${esc(label.slice(0, 14))}</text>` : '') + '</g>';
    }
    for (const e of layout.loops) {
      edgesSvg += `<g class="cfg-edge ${esc(e.kind)}"><title>${esc(`bb${e.from} → bb${e.to}`)}</title><path d="${loopPath(layout.pos.get(e.from))}" marker-end="url(#cfg-arrow-${esc(e.kind)})"/></g>`;
    }

    let nodesSvg = '';
    for (const b of f.blocks) {
      const { x, y, h } = layout.pos.get(b.id);
      const info = lines.get(b.id);
      const dim = state.slice && !sliceBlocks.has(b.id) ? 'opacity="0.28"' : '';
      const stroke = b.is_loop_header ? '#d29922' : b.is_diverging ? '#f85149' : b.is_cleanup ? '#8b949e' : '#30363d';
      const dash = b.is_cleanup ? 'stroke-dasharray="4,3"' : '';
      const head = `bb${b.id} · L${b.start_line}${b.end_line > b.start_line ? '-' + b.end_line : ''}${b.is_loop_header ? ' [loop]' : ''}${b.is_cleanup ? ' [drop]' : ''}`;
      // every statement is in the tooltip, whatever the box shows
      const full = [head, ...(b.summary || []).map((st) => `  ${st}`), `→ ${b.terminator}`].join('\n');
      let row = 0;
      const text = (content, cls) => `<text class="${cls}" x="${x + 8}" y="${y + 18 + 16 * row++}">${esc(content)}</text>`;
      let body = text(head, 'cfg-head');
      for (const st of info.shown) body += text(cfgClip(st), 'cfg-stmt');
      if (info.hidden) body += text(`+${info.hidden} more statement${info.hidden === 1 ? '' : 's'} · click to show`, 'cfg-more');
      body += text(cfgClip(b.terminator), 'cfg-term');
      nodesSvg += `<g class="cfg-block${info.expandable ? ' expandable' : ''}" data-block="${b.id}" ${dim}><title>${esc(full)}</title>`
        + `<rect x="${x}" y="${y}" width="${CFG_W}" height="${h}" rx="6" fill="#161b22" stroke="${stroke}" stroke-width="1.5" ${dash}/>${body}</g>`;
    }
    const kinds = ['fallthrough', 'branch_true', 'branch_false', 'switch_case', 'loop_back', 'drop_cleanup'];
    const svgH = Math.max(240, layout.height);
    $('cfg-svg-host').innerHTML = `<svg width="${layout.width}" height="${svgH}" viewBox="0 0 ${layout.width} ${svgH}">
      <defs>${kinds.map((k) => `<marker id="cfg-arrow-${k}" class="cfg-arrow ${k}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto"><path d="M 0 1 L 10 5 L 0 9 z"/></marker>`).join('')}</defs>
      ${edgesSvg}${nodesSvg}</svg>`;
    $('cfg-svg-host').querySelectorAll('.cfg-block.expandable').forEach((el) => {
      activate(el, () => toggleCfgBlock(Number(el.dataset.block)), `Block ${el.dataset.block}: show or hide its statements`);
    });
  }

  function toggleCfgBlock(id) {
    if (state.cfgExpanded.has(id)) state.cfgExpanded.delete(id);
    else state.cfgExpanded.add(id);
    renderCfg();
  }

  async function runSlice(file, offset) {
    const current = ticket('slice');
    const dir = $('slice-dir').value;
    $('slice-status').textContent = 'Computing slice…';
    try {
      const slice = await atRevision(`/api/slice?file=${encodeURIComponent(file)}&offset=${offset}&direction=${dir}`);
      if (!current()) return;
      if (slice.symbol_id !== state.flow?.symbol_id) throw new Error('Select a local in the displayed function.');
      state.slice = slice;
      $('slice-status').textContent = `Focused on ${slice.target_name} (${slice.direction}) · ${slice.focus_spans.length} spans, ${slice.move_spans.length} moves, ${slice.drop_spans.length} drops`;
      renderFlow();
    } catch (err) {
      if (!current()) return;
      state.slice = null;
      $('slice-status').textContent = err.message;
      renderFlow();
    }
  }

  async function loadErrorFlow() {
    const current = ticket('errors');
    $('errors-svg-host').textContent = 'Loading error flow…';
    clear(['errors-table-wrap']);
    try {
      const errors = await atRevision(`/api/errors?scope=${state.scope}`);
      if (!current()) return;
      state.errors = errors;
    } catch (err) {
      if (current()) $('errors-svg-host').textContent = err.message;
      return;
    }
    const ef = state.errors;
    if (!ef.nodes.length) {
      $('errors-svg-host').innerHTML = `<div class="empty">No Result/Option error flows found in this scope.</div>`;
      $('errors-table-wrap').innerHTML = '';
      return;
    }
    renderErrorFlow();
  }

  const ERROR_NODE_LIMIT = 40;
  const ERROR_ROW_LIMIT = 400;
  /** The functions an error passes through, each edge from the function that returns it to the one that receives it. */
  function renderErrorFlow() {
    const ef = state.errors;
    if (!ef) return;
    const boxW = 200, boxH = 44;
    // functions that pass errors on first, so that the limit leaves out the ones nothing leads to
    const between = ef.edges.filter((e) => e.from !== e.to);
    const linked = new Set(between.flatMap((e) => [e.from, e.to]));
    const shown = [...ef.nodes.filter((n) => linked.has(n.symbol_id)), ...ef.nodes.filter((n) => !linked.has(n.symbol_id))].slice(0, ERROR_NODE_LIMIT);
    const ids = new Set(shown.map((n) => n.symbol_id));
    const edges = [];
    const byKey = new Map();
    for (const e of between) {
      if (!ids.has(e.from) || !ids.has(e.to)) continue;
      const key = `${e.from}\u0000${e.to}\u0000${e.kind}`;
      if (byKey.has(key)) { byKey.get(key).lines.push(e.line); continue; }
      const edge = { from: e.from, to: e.to, kind: e.kind, error_type: e.error_type, into: e.into, lines: [e.line] };
      byKey.set(key, edge);
      edges.push(edge);
    }
    const layout = layeredLayout(shown.map((n) => ({ id: n.symbol_id, w: boxW, h: boxH })), edges, { maxRow: 6 });
    state.errorsLayout = layout;
    const name = new Map(ef.nodes.map((n) => [n.symbol_id, n.qualified]));
    let svg = '';
    for (const route of layout.routes) {
      const e = route.edge;
      const tip = `${name.get(e.to)} ${e.kind} ${e.error_type} from ${name.get(e.from)}${e.into ? `, wrapped in ${e.into}` : ''} (line ${e.lines.join(', ')})`;
      svg += `<g class="err-edge ${esc(e.kind)}" data-from="${esc(e.from)}" data-to="${esc(e.to)}"><title>${esc(tip)}</title>`
        + `<path d="${routePath(route.points)}" marker-end="url(#err-arrow-${esc(e.kind)})"/></g>`;
    }
    for (const n of shown) {
      const { x, y } = layout.pos.get(n.symbol_id);
      svg += `<g class="node-box" data-sym="${esc(n.symbol_id)}"><title>${esc(`${n.qualified}\n${n.file}:${n.line}\n${n.error_type === 'handled' ? 'returns no error: what reaches it stops here' : `returns ${n.error_type}`}`)}</title>
        <rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="6" fill="#161b22" stroke="#bc8cff" stroke-width="1.4"/>
        <text x="${x+8}" y="${y+18}" fill="#e6edf3" font-size="11" font-family="ui-monospace,monospace">${esc(n.qualified.slice(0, 26))}</text>
        ${n.error_type === 'handled'
          ? `<text x="${x+8}" y="${y+34}" fill="#8b949e" font-size="10">returns no error</text>`
          : `<text x="${x+8}" y="${y+34}" fill="#f85149" font-size="10">${esc(n.error_type.slice(0, 30))}</text>`}</g>`;
    }
    const kinds = ['propagates', 'handles', 'discards', 'unresolved', 'constructs'];
    const svgH = Math.max(200, layout.height);
    $('errors-limit').textContent = ef.nodes.length > shown.length
      ? `Diagram shows ${shown.length} of ${ef.nodes.length} functions, those that pass errors on first; the table below lists the rest.` : '';
    $('errors-svg-host').innerHTML = `<svg width="${layout.width}" height="${svgH}" viewBox="0 0 ${layout.width} ${svgH}">
      <defs>${kinds.map((k) => `<marker id="err-arrow-${k}" class="err-arrow ${k}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10z"/></marker>`).join('')}</defs>${svg}</svg>`;
    $('errors-svg-host').querySelectorAll('[data-sym]').forEach((el) => {
      if (symMap().has(el.dataset.sym)) activate(el, () => { selectCallSymbol(el.dataset.sym); switchTab('calls'); }, name.get(el.dataset.sym));
    });
    const rows = ef.edges.slice(0, ERROR_ROW_LIMIT);
    $('errors-table-wrap').innerHTML = (ef.edges.length > rows.length ? `<p class="muted">Showing ${rows.length} of ${ef.edges.length} rows. Narrow the scope to see the rest.</p>` : '')
      + `<table><thead><tr><th>Kind</th><th>From</th><th>To</th><th>Error Type</th><th>Line</th></tr></thead><tbody>` +
      rows.map((e) => `<tr><td><span class="badge ${e.kind === 'propagates' ? 'red' : e.kind === 'handles' ? 'green' : 'amber'}">${esc(e.kind)}</span></td><td><code>${esc(e.from)}</code></td><td><code>${esc(e.to)}</code></td><td>${esc(e.error_type)}${e.into ? ` → ${esc(e.into)}` : ''}</td><td>L${e.line}</td></tr>`).join('') + `</tbody></table>`;
  }

  // --- 6. Runtime Trace & Coverage ----------------------------------------------------------
  const SMALLER = 4294967295; // FlameNode.node of the "(N smaller)" node
  const FLAME_ROW = 18;
  const LANE_ROW = 14;
  const LANE_HEAD = 18;
  const AXIS = 22;
  const MAX_LANE_ROWS = 40;
  const STRUCTURE_PAGE_SIZE = 25;
  const trace = {
    active: null,
    files: [],
    pickerBusy: false,
    fnByIndex: new Map(),
    flameRoots: [],
    flameStack: [],
    flameBars: [],
    view: null,
    lanes: new Map(),
    laneLayout: [],
    fetchGen: 0,
    fetchTimer: 0,
    sort: { key: 'self_ns', desc: true },
    selected: null,
    drag: null,
  };
  const structure = {
    segment: null,
    stream: null,
    region: null,
    frame: null,
    frameOffset: 0,
    regionOffset: 0,
    frames: null,
    regions: null,
    visibleFrames: [],
    visibleRegions: [],
    timelineHits: [],
    generation: 0,
  };

  function fmtNs(ns) {
    if (ns < 1e3) return `${Math.round(ns)} ns`;
    if (ns < 1e6) return `${(ns / 1e3).toFixed(ns < 1e4 ? 2 : 1)} µs`;
    if (ns < 1e9) return `${(ns / 1e6).toFixed(ns < 1e7 ? 2 : 1)} ms`;
    return `${(ns / 1e9).toFixed(2)} s`;
  }
  const fmtCount = (n) => Number(n).toLocaleString();
  function fmtBytes(n) {
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let i = 0;
    while (n >= 1024 && i < units.length - 1) { n /= 1024; i++; }
    return `${n.toFixed(i ? 1 : 0)} ${units[i]}`;
  }

  const PALETTE = ['#2563eb', '#7c3aed', '#0891b2', '#059669', '#d97706', '#dc2626', '#db2777', '#4f46e5'];
  function colorFor(s) {
    let h = 0;
    for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0;
    return PALETTE[h % PALETTE.length];
  }
  const cssVar = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

  function traceUrl(url) {
    if (!trace.active) return url;
    return url + (url.includes('?') ? '&' : '?') + `generation=${trace.active.generation}`;
  }

  function updateTracePicker() {
    const select = $('trace-file');
    select.disabled = trace.pickerBusy || !trace.files.length;
    $('trace-load').disabled = select.disabled || !select.value || !!state.traceLoading;
    $('trace-refresh').disabled = trace.pickerBusy;
    $('trace-active').textContent = trace.active ? `Active recording: ${trace.active.name}` : '';
  }

  function tracePickerStatus(message) {
    const status = $('trace-picker-status');
    status.textContent = message;
    status.hidden = !message;
  }

  async function refreshTraces() {
    if (trace.pickerBusy) return;
    trace.pickerBusy = true;
    updateTracePicker();
    try {
      const { files, active } = await api('/api/traces');
      trace.files = files;
      const select = $('trace-file');
      const chosen = select.value || active?.name;
      select.innerHTML = '<option value="">Select a recording</option>' +
        files.map((name) => `<option value="${esc(name)}">${esc(name)}</option>`).join('');
      select.value = files.includes(chosen) ? chosen : '';
      tracePickerStatus(files.length ? '' : 'No recordings in .ebe/traces/. Record one with ebe run --trace or ebe test --trace, then refresh.');
      return showTrace(active);
    } catch (err) {
      tracePickerStatus(err.message);
    } finally {
      trace.pickerBusy = false;
      updateTracePicker();
    }
  }

  async function requestTrace() {
    const file = $('trace-file').value;
    if (!file || trace.pickerBusy || state.traceLoading) return;
    trace.pickerBusy = true;
    tracePickerStatus('');
    updateTracePicker();
    try {
      const res = await fetch(`/api/trace/load?file=${encodeURIComponent(file)}`, {
        method: 'POST',
        headers: { 'X-Ebe-Inspect': '1' },
      });
      if (!res.ok) throw new Error(await res.text());
      return showTrace(await res.json());
    } catch (err) {
      tracePickerStatus(err.message);
    } finally {
      trace.pickerBusy = false;
      updateTracePicker();
    }
  }

  function showTrace(active) {
    if (active?.generation === trace.active?.generation) return;
    trace.active = active;
    state.traceError = null;
    state.traceLoading = active ? { read: 0, total: 0 } : null;
    setTraceReport(null);
    updateTracePicker();
    if (active) return pollTrace(active);
  }

  async function pollTrace(active) {
    if (trace.active !== active) return;
    try {
      const res = await fetch(traceUrl('/api/trace'));
      if (res.status === 202) {
        const p = await res.json();
        if (trace.active !== active) return;
        state.traceLoading = p;
        renderTraceSummary();
        setTimeout(() => pollTrace(active), 400);
        return;
      }
      if (!res.ok) throw new Error(await res.text());
      const report = await res.json();
      if (trace.active !== active) return;
      state.traceLoading = null;
      setTraceReport(report);
    } catch (err) {
      if (trace.active !== active) return;
      state.traceLoading = null;
      state.traceError = err.message;
      renderTrace();
    }
    updateTracePicker();
  }

  function setTraceReport(t) {
    state.trace = t;
    trace.fetchGen++;
    clearTimeout(trace.fetchTimer);
    trace.fnByIndex = new Map((t?.functions || []).map((f) => [f.index, f]));
    trace.flameRoots = t?.flame || [];
    trace.flameStack = [];
    trace.flameBars = [];
    trace.view = t ? { start: 0, end: Math.max(1, t.total_ns) } : null;
    trace.lanes.clear();
    trace.laneLayout = [];
    trace.selected = null;
    trace.drag = null;
    structure.frames = null;
    structure.regions = null;
    structure.timelineHits = [];
    $('timeline-canvas').classList.toggle('dragging', false);
    $('timeline-status').textContent = '';
    $('trace-detail').innerHTML = t ? '<p class="muted">Click a call in the timeline, the flame graph or the table.</p>' : '';
    hideTip();
    initTraceStructure();
    renderTrace();
    scheduleTimelineFetch(0);
  }

  function renderTrace() {
    renderTraceSummary();
    renderFunctions();
    renderTraceTables();
    renderCoverage();
    drawTrace();
  }

  function initTraceStructure() {
    const segments = state.trace?.frame_segments || [];
    $('trace-structure').hidden = !segments.length;
    $('trace-process-label').hidden = segments.length < 2;
    $('trace-process').innerHTML = segments.map((s) =>
      `<option value="${s.segment}">Process ${s.process_id} · segment ${s.segment + 1}</option>`).join('');
    return selectTraceSegment(segments[0] || null);
  }

  function selectTraceSegment(segment) {
    structure.segment = segment;
    $('trace-stream-label').hidden = !segment?.streams.length;
    $('trace-stream').innerHTML = (segment?.streams || []).map((s) =>
      `<option value="${s.id}">${esc(s.name || '(unnamed stream)')}</option>`).join('');
    structure.region = null;
    structure.regionOffset = 0;
    return selectTraceStream(segment?.streams[0] || null);
  }

  function selectTraceStream(stream) {
    structure.stream = stream;
    structure.frame = null;
    structure.frameOffset = 0;
    structure.visibleFrames = [];
    structure.visibleRegions = [];
    if (!structure.segment) {
      structure.generation++;
      return;
    }
    const loading = fetchStructurePages();
    scheduleTimelineFetch(0);
    return loading;
  }

  function structureUrl(kind) {
    const base = traceUrl(`/api/trace/${kind}?segment=${structure.segment.segment}`);
    return kind === 'frames' ? `${base}&stream=${structure.stream.id}` : base;
  }

  function traceMemoryCells(memory) {
    return memory
      ? [fmtBytes(memory.live_bytes), fmtBytes(memory.peak_bytes), fmtBytes(memory.allocated_bytes), fmtCount(memory.allocations)]
      : ['—', '—', '—', '—'];
  }

  function changeStructurePage(kind, offset) {
    if (kind === 'frame') structure.frameOffset = offset;
    else structure.regionOffset = offset;
    return fetchStructurePages();
  }

  function drawStructurePager(kind, page, offset) {
    const host = $(`trace-${kind}-page`);
    host.innerHTML = '';
    if (!page || page.total <= STRUCTURE_PAGE_SIZE) return;
    host.innerHTML =
      `<button class="btn" type="button" data-prev ${offset ? '' : 'disabled'} aria-label="Previous ${kind} page">Previous</button>` +
      `<span class="muted">${fmtCount(offset + 1)}–${fmtCount(offset + page.items.length)} of ${fmtCount(page.total)}</span>` +
      `<button class="btn" type="button" data-next ${offset + page.items.length < page.total ? '' : 'disabled'} aria-label="Next ${kind} page">Next</button>`;
    host.querySelector('[data-prev]')?.addEventListener('click', () => changeStructurePage(kind, Math.max(0, offset - STRUCTURE_PAGE_SIZE)));
    host.querySelector('[data-next]')?.addEventListener('click', () => changeStructurePage(kind, offset + STRUCTURE_PAGE_SIZE));
  }

  function renderStructurePages(error) {
    const region = structure.region;
    const regions = structure.regions?.items || [];
    const frames = structure.frames?.items || [];
    $('trace-clear-region').disabled = !region;
    $('trace-frame-heading').textContent = region ? `Frames in ${region.name || '(unnamed region)'}` : 'Frames';
    const status = (page, empty) => `<p class="muted">${esc(error || (page ? empty : 'Loading…'))}</p>`;
    $('trace-region-table').innerHTML = regions.length
      ? `<table><thead><tr><th>Region</th><th>Duration</th></tr></thead><tbody>${regions.map((r, i) =>
        `<tr><td style="padding-left:${8 + Math.min(r.depth, 12) * 12}px"><button class="btn" type="button" data-region-row="${i}" aria-pressed="${region?.id === r.id}">${esc(r.name || '(unnamed region)')}</button></td>` +
        `<td>${fmtNs(r.end_ns - r.start_ns)}${r.complete ? '' : ' (incomplete)'}</td></tr>`).join('')}</tbody></table>`
      : status(structure.regions, 'No regions recorded.');
    $('trace-frame-table').innerHTML = frames.length
      ? `<table><thead><tr><th>Frame</th><th>Duration</th><th>Live heap</th><th>Peak heap</th><th>Allocated</th><th>Allocations</th></tr></thead><tbody>${frames.map((f, i) =>
        `<tr><td><button class="btn" type="button" data-frame-row="${i}" aria-pressed="${structure.frame?.number === f.number}">${fmtCount(f.number)}</button></td>` +
        `<td>${fmtNs(f.end_ns - f.start_ns)}${f.complete ? '' : ' (incomplete)'}</td>` +
        traceMemoryCells(f.memory).map((text) => `<td>${text}</td>`).join('') + '</tr>').join('')}</tbody></table>`
      : status(structure.frames, 'No frames recorded for this selection.');
    $('trace-region-table').querySelectorAll('[data-region-row]').forEach((el) =>
      el.addEventListener('click', () => selectTraceRegion(regions[Number(el.dataset.regionRow)])));
    $('trace-frame-table').querySelectorAll('[data-frame-row]').forEach((el) =>
      el.addEventListener('click', () => selectTraceFrame(frames[Number(el.dataset.frameRow)])));
    drawStructurePager('region', structure.regions, structure.regionOffset);
    drawStructurePager('frame', structure.frames, structure.frameOffset);
    renderStructureSelection();
  }

  function renderStructureSelection() {
    const region = structure.region;
    const frame = structure.frame;
    const caption = ['Live heap', 'Peak heap', 'Allocated', 'Allocations'];
    const frameMemory = traceMemoryCells(frame?.memory);
    const streamName = (id) => structure.segment?.streams.find((s) => s.id === id)?.name || 'Frame stream';
    $('trace-region-detail').innerHTML = region ? `<div class="trace-selection">
      <h4>${esc(region.name || '(unnamed region)')} · ${fmtNs(region.end_ns - region.start_ns)}${region.complete ? '' : ' (incomplete)'}</h4>
      ${region.streams.length ? `<div class="table-wrap"><table><thead><tr><th>Stream</th><th>Complete frames</th><th>Measured frames</th><th>Median time</th>
      ${caption.map((c) => `<th>Median ${c.toLowerCase()}</th>`).join('')}</tr></thead><tbody>
      ${region.streams.map((s) => `<tr><td>${esc(streamName(s.stream_id))}</td><td>${fmtCount(s.complete_frames)} / ${fmtCount(s.frames)}</td>
      <td>${fmtCount(s.measured_frames)}</td><td>${s.median_duration_ns == null ? '—' : fmtNs(s.median_duration_ns)}</td>
      ${traceMemoryCells(s.median_memory).map((text) => `<td>${text}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`
      : '<p class="muted">No frame samples in this region.</p>'}
      </div>` : '';
    $('trace-frame-detail').innerHTML = frame ? `<div class="trace-selection">
      <h4>${esc(streamName(frame.stream_id))} · Frame ${fmtCount(frame.number)} · ${fmtNs(frame.end_ns - frame.start_ns)}${frame.complete ? '' : ' (incomplete)'}</h4>
      <p class="muted">${caption.map((text, i) => `${text} ${frameMemory[i]}`).join(' · ')}</p>
      </div>` : '';
  }

  async function fetchStructurePages() {
    if (!structure.segment) return;
    const generation = ++structure.generation;
    structure.frames = null;
    structure.regions = null;
    renderStructurePages();
    try {
      const { stream, region, frameOffset, regionOffset } = structure;
      const page = (offset) => `&offset=${offset}&limit=${STRUCTURE_PAGE_SIZE}`;
      const [regions, frames] = await Promise.all([
        api(structureUrl('regions') + page(regionOffset)),
        stream ? api(structureUrl('frames') + page(frameOffset) + (region ? `&region=${region.id}` : '')) : { items: [], total: 0 },
      ]);
      if (generation !== structure.generation) return;
      structure.regions = regions;
      structure.frames = frames;
      renderStructurePages();
    } catch (err) {
      if (generation === structure.generation) renderStructurePages(err.message);
    }
  }

  function selectTraceRegion(region) {
    structure.region = region;
    structure.frame = null;
    structure.frameOffset = 0;
    if (region) setView(region.start_ns, region.end_ns, 1);
    return fetchStructurePages();
  }

  function selectTraceFrame(frame) {
    structure.frame = frame;
    renderStructurePages();
    setView(frame.start_ns, frame.end_ns, 1);
  }

  /** Redraws the canvases: on load, on resize and when the tab is shown (hidden canvases have no size). */
  function drawTrace() {
    if (!$('panel-trace').classList.contains('active')) return;
    drawFlame();
    drawTimeline();
  }

  function renderTraceSummary() {
    const t = state.trace;
    const cov = state.coverage;
    const loading = state.traceLoading;
    const warnings = t?.warnings?.join(' · ') || state.traceError || '';
    $('trace-warnings').textContent = loading
      ? `Loading the trace… ${loading.total ? Math.floor((loading.read * 100) / loading.total) : 0}% of ${fmtBytes(loading.total || 0)}`
      : warnings;
    const rec = t?.recording;
    const recText = rec ? fmtBytes(rec.bytes) + (rec.capped ? ' (limit hit)' : rec.unfinished ? ' (unfinished)' : '') : 'none';
    $('trace-stats').innerHTML = `
      <div class="stat"><div class="k">Trace Duration</div><div class="v">${t ? fmtNs(t.total_ns) : 'none'}</div></div>
      <div class="stat"><div class="k">Trace Events</div><div class="v">${t ? fmtCount(t.total_events) : 0}</div></div>
      <div class="stat"><div class="k">Threads</div><div class="v">${t ? (t.thread_info?.length || t.threads.length) : 0}</div></div>
      <div class="stat ${rec && (rec.capped || rec.unfinished || rec.dropped) ? 'danger' : ''}"><div class="k">Recording</div><div class="v">${esc(recText)}</div></div>
      ${rec && rec.dropped ? `<div class="stat danger"><div class="k">Dropped Events</div><div class="v">${fmtCount(rec.dropped)}</div></div>` : ''}
      <div class="stat"><div class="k">Line Coverage</div><div class="v">${cov && cov.total_lines ? ((cov.covered_lines * 100) / cov.total_lines).toFixed(1) + '%' : 'none'}</div></div>
    `;
  }

  function renderCoverage() {
    const cov = state.coverage;
    if (state.coverageError) {
      $('coverage-summary').textContent = state.coverageError;
    } else if (cov && cov.total_lines) {
      // per file, with the lines that did not run, as `ebe test --coverage` prints them
      const files = Object.entries(cov.file_lines || {}).map(([file, lines]) => {
        const missed = Object.entries(lines).filter(([, hits]) => !hits).map(([line]) => Number(line)).sort((a, b) => a - b);
        const ranges = [];
        for (const line of missed) {
          const last = ranges[ranges.length - 1];
          if (last && last[1] === line - 1) last[1] = line;
          else ranges.push([line, line]);
        }
        const total = Object.keys(lines).length;
        return { file, c: { hit: total - missed.length, total }, missed: ranges.map(([a, b]) => (a === b ? `${a}` : `${a}-${b}`)).join(', ') };
      }).filter((f) => f.c.total).sort((a, b) => a.c.hit / a.c.total - b.c.hit / b.c.total || cmp(a.file, b.file));
      $('coverage-summary').innerHTML = `<p><strong>${cov.covered_lines}/${cov.total_lines}</strong> lines covered (${((cov.covered_lines*100)/cov.total_lines).toFixed(1)}%). `
        + `Source panes mark each line, and the Architecture tab has coverage per package and function${$('coverage-toggle').checked ? '' : ' (tick Coverage in the header)'}.</p>`
        + `<div class="table-wrap"><table><thead><tr><th>File</th><th>Cov</th><th>Lines</th><th>Missed lines</th></tr></thead><tbody>`
        + files.map((f) => `<tr><td><code>${esc(f.file)}</code></td>${covCell(f.c)}<td>${f.c.hit}/${f.c.total}</td><td class="muted missed-lines" title="${esc(f.missed)}">${esc(f.missed.length > 60 ? `${f.missed.slice(0, 58)}…` : f.missed)}</td></tr>`).join('')
        + '</tbody></table></div>';
    } else {
      $('coverage-summary').innerHTML = `<p class="muted">Pass <code>--coverage &lt;dir-or-lcov&gt;</code> to overlay test coverage.</p>`;
    }
    renderTraceSummary();
  }

  function renderTraceTables() {
    const t = state.trace;
    if (!t) {
      $('sequence-wrap').innerHTML = '';
      $('dynamic-edges-wrap').innerHTML = '';
      return;
    }
    $('sequence-wrap').innerHTML = `<table><thead><tr><th>From</th><th>To</th><th>Function</th><th>Count</th><th>Total</th></tr></thead><tbody>` +
      t.sequence.map((s) => `<tr><td><code>${esc(pkgLabel(s.from_package))}</code></td><td><code>${esc(pkgLabel(s.to_package))}</code></td><td><code>${esc(s.name)}</code></td><td>${fmtCount(s.count)}</td><td>${fmtNs(s.total_ns)}</td></tr>`).join('') + `</tbody></table>`;
    const TIME_TIP = 'Time inside the calls of the edge, summed over the threads. A call inside another call of the same edge (recursion) is counted once, in the outer one.';
    $('dynamic-edges-wrap').innerHTML = `<p>Showing ${Math.min(40, t.dynamic_edges.length)} of ${t.dynamic_edges.length} dynamic edges</p><table><thead><tr><th>Caller</th><th>Callee</th><th>Calls</th><th title="${TIME_TIP}">Inclusive</th></tr></thead><tbody>` +
      t.dynamic_edges.slice(0, 40).map((e) => `<tr><td><code title="${esc(e.from)}">${esc(traceName(e.from))}</code></td><td><code title="${esc(e.to)}">${esc(traceName(e.to))}</code></td><td>${fmtCount(e.calls)}</td><td>${fmtNs(e.total_ns)}</td></tr>`).join('') + `</tbody></table>`;
  }

  /**
   * The name of the traced function with the linker symbol `symbol`: its package and its name
   * as the trace's map has it. A symbol the map lacks is shown without its mangling.
   */
  function traceName(symbol) {
    if (trace.fnBySymbolFor !== state.trace) {
      trace.fnBySymbol = new Map((state.trace?.functions || []).map((f) => [f.symbol_id, f]));
      trace.fnBySymbolFor = state.trace;
    }
    const f = trace.fnBySymbol.get(symbol);
    if (f) return `${pkgPrefix(f.package)}${f.name}`;
    const mangled = /^_E\d+_\d+_(.+?)(?:_[0-9a-f]{16})?$/.exec(symbol);
    return mangled ? mangled[1] : symbol;
  }

  // Functions table
  const FN_COLUMNS = [
    ['name', 'Function', false, 'A method has its type, and its trait when it is of an impl; a generic function its type arguments'],
    ['package', 'Package', false, ''], ['calls', 'Calls', true, ''],
    ['self_ns', 'Self', true, 'Time in the function and not in the traced functions it called, by the clock: a function that waits (a join, a sleep, a lock) is charged for the wait'],
    ['inclusive_ns', 'Inclusive', true, 'Time between the function being entered and returning, a recursive call counted once'],
    ['max_ns', 'Longest', true, 'The longest single call'],
  ];
  function renderFunctions() {
    const fns = state.trace?.functions || [];
    if (!fns.length) {
      $('functions-wrap').innerHTML = '';
      $('functions-status').textContent = '';
      return;
    }
    const q = $('trace-search').value.trim().toLowerCase();
    const { key, desc } = trace.sort;
    const rows = fns.filter((f) => !q || f.name.toLowerCase().includes(q));
    rows.sort((a, b) => {
      const x = a[key], y = b[key];
      const c = typeof x === 'string' ? x.localeCompare(y) : x - y;
      return desc ? -c : c;
    });
    const shown = rows.slice(0, 200);
    $('functions-status').textContent = `${shown.length} of ${rows.length}${q ? ' matching' : ''} functions`;
    $('functions-wrap').innerHTML = `<table><thead><tr>${FN_COLUMNS.map(([k, label, num, tip]) =>
      `<th data-sort="${k}" title="${esc(tip)}" class="${num ? 'num' : ''}${k === key ? ' sorted' : ''}" aria-sort="${k === key ? (desc ? 'descending' : 'ascending') : 'none'}">${label}${k === key ? (desc ? ' ▾' : ' ▴') : ''}</th>`).join('')}</tr></thead><tbody>` +
      shown.map((f) => `<tr data-index="${f.index}" tabindex="0"><td><code>${esc(f.name)}</code></td><td><code>${esc(pkgLabel(f.package))}</code></td><td class="num">${fmtCount(f.calls)}</td><td class="num">${fmtNs(f.self_ns)}</td><td class="num">${fmtNs(f.inclusive_ns)}</td><td class="num">${fmtNs(f.max_ns)}</td></tr>`).join('') +
      `</tbody></table>`;
  }

  function selectTraceCall(sel) {
    trace.selected = sel;
    const f = sel.fn;
    if (!f) return;
    const lines = [];
    if (sel.dur != null) lines.push(`<p>${fmtNs(sel.dur)} at ${fmtNs(sel.start)}${sel.open ? ' (had not returned)' : ''}${sel.thread ? ` on ${esc(sel.thread)}` : ''}</p>`);
    if (sel.node) lines.push(`<p>${fmtNs(sel.node.inclusive_ns)} inclusive, ${fmtNs(sel.node.exclusive_ns)} self, ${fmtCount(sel.node.calls)} calls on this path</p>`);
    if (f.calls != null) lines.push(`<p class="muted">All calls: ${fmtCount(f.calls)} · ${fmtNs(f.self_ns)} self · ${fmtNs(f.inclusive_ns)} inclusive · longest ${fmtNs(f.max_ns)}</p>`);
    const sym = graphSymbolFor(f);
    $('trace-detail').innerHTML = `<p><code>${esc(f.name)}</code></p>` +
      (f.file ? `<p class="muted"><code>${esc(f.file)}:${f.line || 1}</code></p>` : '') +
      lines.join('') +
      `<div class="links">${sym ? '<button type="button" class="btn" id="trace-open-call">Open in Call Explorer</button>' : ''}${editorLinks(f.file, f.line)}</div>`;
    const btn = $('trace-open-call');
    if (btn) btn.addEventListener('click', () => { switchTab('calls'); selectCallSymbol(sym.id); });
  }

  /** The graph symbol of a traced function: the trace knows its linker symbol, file and line. */
  function graphSymbolFor(f) {
    if (!state.graph || !f) return null;
    const byId = symMap().get(f.symbol_id);
    if (byId) return byId;
    const fns = state.graph.symbols.filter((s) => FN_KINDS.includes(s.kind));
    return fns.find((s) => s.file === f.file && s.start_line === f.line)
      || fns.find((s) => s.file === f.file && s.name === f.name)
      || null;
  }

  // Tooltip
  function showTip(event, html) {
    const tip = $('trace-tip');
    tip.innerHTML = html;
    tip.style.display = '';
    const pad = 14;
    const w = tip.offsetWidth, h = tip.offsetHeight;
    let x = event.clientX + pad, y = event.clientY + pad;
    if (x + w > window.innerWidth - 4) x = event.clientX - w - pad;
    if (y + h > window.innerHeight - 4) y = event.clientY - h - pad;
    tip.style.left = `${Math.max(4, x)}px`;
    tip.style.top = `${Math.max(4, y)}px`;
  }
  const hideTip = () => { $('trace-tip').style.display = 'none'; };

  /** Sizes `canvas` to its host's width and `height` CSS pixels and returns a context in CSS pixels. */
  function prepareCanvas(canvas, height) {
    const dpr = window.devicePixelRatio || 1;
    const width = canvas.parentElement.clientWidth;
    canvas.style.height = `${height}px`;
    canvas.width = Math.max(1, Math.floor(width * dpr));
    canvas.height = Math.max(1, Math.floor(height * dpr));
    const ctx = canvas.getContext('2d');
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.font = `11px ${cssVar('--mono') || 'monospace'}`;
    ctx.textBaseline = 'middle';
    return { ctx, width };
  }

  function fitText(ctx, text, room) {
    if (room < 18) return '';
    if (ctx.measureText(text).width <= room) return text;
    const ch = ctx.measureText('m').width || 7;
    const n = Math.floor(room / ch) - 1;
    return n > 1 ? text.slice(0, n) + '…' : '';
  }

  function drawEmpty(canvas, message) {
    const { ctx, width } = prepareCanvas(canvas, 60);
    ctx.fillStyle = cssVar('--muted');
    ctx.textAlign = 'center';
    ctx.fillText(message, width / 2, 30);
    ctx.textAlign = 'left';
  }

  // Flame graph
  function drawFlame() {
    const canvas = $('flame-canvas');
    const roots = trace.flameRoots;
    $('flame-reset-btn').style.display = trace.flameStack.length ? '' : 'none';
    $('flame-up-btn').style.display = trace.flameStack.length ? '' : 'none';
    trace.flameBars = [];
    if (!roots.length) {
      $('flame-status').textContent = '';
      drawEmpty(canvas, state.traceLoading ? 'Loading…' : state.trace ? 'The trace recorded no calls.' : 'Select a recording to see its calls.');
      return;
    }
    const total = Math.max(1, roots.reduce((acc, n) => acc + n.inclusive_ns, 0));
    let maxDepth = 0;
    let count = 0;
    const collect = (nodes, depth, start) => {
      let left = start;
      for (const n of nodes) {
        trace.flameBars.push({ node: n, depth, x0: left / total, x1: (left + n.inclusive_ns) / total });
        maxDepth = Math.max(maxDepth, depth);
        count++;
        collect(n.children || [], depth + 1, left);
        left += n.inclusive_ns;
      }
    };
    collect(roots, 0, 0);
    const path = trace.flameStack.map((s) => s.name).concat(trace.flameStack.length ? [roots[0].name] : []).filter((n) => n !== null);
    // the widths add the time of every thread, so the total can be more than the recording lasts
    const threads = state.trace?.thread_info?.length || state.trace?.threads?.length || 1;
    const whole = !trace.flameStack.length && state.trace
      ? ` summed over ${threads} thread${threads === 1 ? '' : 's'} (the recording lasts ${fmtNs(state.trace.total_ns)})` : '';
    $('flame-status').textContent = (path.length ? `Zoomed into ${path.join(' › ')} · ` : '')
      + `${fmtNs(total)} in traced calls${whole} · ${fmtCount(count)} nodes shown; smaller calls are merged.`;
    const { ctx, width } = prepareCanvas(canvas, (maxDepth + 1) * FLAME_ROW + 2);
    const q = $('trace-search').value.trim().toLowerCase();
    const textColor = '#fff';
    for (const bar of trace.flameBars) {
      const x = bar.x0 * width;
      const w = (bar.x1 - bar.x0) * width;
      if (w < 0.5) continue;
      const n = bar.node;
      const y = bar.depth * FLAME_ROW;
      const smaller = n.node === SMALLER;
      ctx.globalAlpha = q && !n.name.toLowerCase().includes(q) ? 0.25 : 1;
      ctx.fillStyle = smaller ? '#6b7280' : colorFor(n.package || n.name);
      ctx.fillRect(x, y + 1, Math.max(0.5, w - 1), FLAME_ROW - 2);
      const label = fitText(ctx, n.name, w - 6);
      if (label) {
        ctx.fillStyle = textColor;
        ctx.fillText(label, x + 3, y + FLAME_ROW / 2);
      }
    }
    ctx.globalAlpha = 1;
  }

  function flameBarAt(event) {
    const canvas = $('flame-canvas');
    const rect = canvas.getBoundingClientRect();
    const fx = (event.clientX - rect.left) / rect.width;
    const depth = Math.floor((event.clientY - rect.top) / FLAME_ROW);
    return trace.flameBars.find((b) => b.depth === depth && fx >= b.x0 && fx < b.x1 && (b.x1 - b.x0) * rect.width >= 0.5);
  }

  function nodeFn(n) {
    // flame nodes carry their own name and source; add the per-function totals when known
    const f = state.trace?.functions?.find((x) => x.symbol_id === n.symbol_id);
    return f || { name: n.name, symbol_id: n.symbol_id, file: n.file, line: n.line };
  }

  async function zoomFlame(bar) {
    const n = bar.node;
    if (n.node === SMALLER) return;
    if (trace.flameStack.length === 0 && bar.depth === 0 && trace.flameRoots.length === 1) return;
    const recording = state.trace;
    try {
      const sub = await api(traceUrl(`/api/trace/flame?node=${n.node}&budget=3000`));
      if (state.trace !== recording || !sub.length) return;
      trace.flameStack.push({ roots: trace.flameRoots, name: trace.flameRoots.length === 1 ? trace.flameRoots[0].name : null });
      trace.flameRoots = sub;
      drawFlame();
    } catch (err) {
      if (state.trace === recording) $('flame-status').textContent = `Could not zoom: ${err.message}`;
    }
  }

  // Timeline
  function laneLayout(startY) {
    // by process, the main thread first, then in the order the threads first recorded
    const threads = (state.trace?.thread_info || []).slice()
      .sort((a, b) => a.process_id - b.process_id || (a.name !== 'main') - (b.name !== 'main') || a.index - b.index);
    let y = startY;
    trace.laneLayout = threads.map((t) => {
      const data = trace.lanes.get(t.index);
      const rows = Math.min(MAX_LANE_ROWS, Math.max(1, (data?.maxDepth ?? 0) + 1));
      const lane = { thread: t, y, rows, height: LANE_HEAD + rows * LANE_ROW + 6 };
      y += lane.height;
      return lane;
    });
    return y;
  }

  function structureLanes() {
    const regionRows = !structure.segment?.region_count ? 0
      : Math.min(MAX_LANE_ROWS, Math.max(1, ...structure.visibleRegions.map((r) => r.depth + 1)));
    const lanes = [];
    let y = AXIS;
    if (regionRows) {
      lanes.push({ y, rows: regionRows, kind: 'region', items: structure.visibleRegions, title: 'Regions' });
      y += LANE_HEAD + regionRows * LANE_ROW + 6;
    }
    if (structure.stream) {
      lanes.push({ y, rows: 1, kind: 'frame', items: structure.visibleFrames, title: structure.stream.name || 'Frame stream' });
      y += LANE_HEAD + LANE_ROW + 6;
    }
    return { lanes, end: y };
  }

  function drawStructureLanes(ctx, lanes, width, start, scale) {
    structure.timelineHits = [];
    for (const lane of lanes) {
      ctx.fillStyle = cssVar('--surface');
      ctx.fillRect(0, lane.y, width, LANE_HEAD);
      ctx.fillStyle = cssVar('--text');
      ctx.fillText(lane.title, 6, lane.y + LANE_HEAD / 2);
      for (const item of lane.items) {
        const row = lane.kind === 'region' ? item.depth : 0;
        if (row >= lane.rows) continue;
        const x = Math.max(0, (item.start_ns - start) * scale);
        const end = Math.min(width, (item.end_ns - start) * scale);
        if (end < 0 || x >= width) continue;
        const w = Math.max(1, end - x);
        const y = lane.y + LANE_HEAD + row * LANE_ROW;
        const title = lane.kind === 'region' ? (item.name || '(unnamed region)') : `Frame ${fmtCount(item.number)}`;
        const selected = lane.kind === 'region' ? item.id === structure.region?.id : item.number === structure.frame?.number;
        ctx.fillStyle = colorFor(lane.kind === 'region' ? title : lane.title);
        ctx.globalAlpha = item.complete ? 1 : 0.55;
        ctx.fillRect(x, y, Math.max(1, w - 1), LANE_ROW - 1);
        ctx.globalAlpha = 1;
        if (selected) {
          ctx.strokeStyle = cssVar('--text');
          ctx.strokeRect(x, y, Math.max(1, w - 1), LANE_ROW - 1);
        }
        const label = fitText(ctx, title, w - 4);
        if (label) {
          ctx.fillStyle = '#fff';
          ctx.fillText(label, x + 2, y + LANE_ROW / 2);
        }
        structure.timelineHits.push({ kind: lane.kind, item, title, x, y, w });
      }
    }
  }

  function niceStep(span, target) {
    const raw = span / Math.max(1, target);
    const p = Math.pow(10, Math.floor(Math.log10(raw)));
    for (const m of [1, 2, 5, 10]) if (m * p >= raw) return m * p;
    return 10 * p;
  }

  function drawTimeline() {
    const canvas = $('timeline-canvas');
    const t = state.trace;
    if (!t || (!t.thread_info?.length && !structure.segment) || !trace.view) {
      structure.timelineHits = [];
      drawEmpty(canvas, state.traceLoading ? 'Loading…' : 'No trace loaded.');
      return;
    }
    const layout = structureLanes();
    const height = laneLayout(layout.end);
    const { ctx, width } = prepareCanvas(canvas, height + 2);
    const { start, end } = trace.view;
    const scale = width / (end - start);
    const muted = cssVar('--muted');
    const border = cssVar('--border');
    // time axis
    ctx.fillStyle = muted;
    ctx.strokeStyle = border;
    const step = niceStep(end - start, width / 110);
    ctx.beginPath();
    for (let s = Math.ceil(start / step) * step; s <= end; s += step) {
      const x = Math.round((s - start) * scale) + 0.5;
      ctx.moveTo(x, AXIS - 6);
      ctx.lineTo(x, height);
      ctx.fillText(fmtNs(s), x + 3, AXIS / 2);
    }
    ctx.globalAlpha = 0.35;
    ctx.stroke();
    ctx.globalAlpha = 1;
    drawStructureLanes(ctx, layout.lanes, width, start, scale);
    const q = $('trace-search').value.trim().toLowerCase();
    for (const lane of trace.laneLayout) {
      const th = lane.thread;
      ctx.fillStyle = cssVar('--surface');
      ctx.fillRect(0, lane.y, width, LANE_HEAD);
      ctx.fillStyle = cssVar('--text');
      ctx.fillText(`${th.name}${t.processes?.length > 1 ? ` (process ${th.process_id})` : ''} · ${fmtCount(th.events)} events`, 6, lane.y + LANE_HEAD / 2);
      const data = trace.lanes.get(th.index);
      if (!data) continue;
      const top = lane.y + LANE_HEAD;
      for (const c of data.calls) {
        if (c.depth >= lane.rows) continue;
        const x0 = (c.start_ns - start) * scale;
        const x1 = (c.start_ns + c.dur_ns - start) * scale;
        if (x1 < 0 || x0 > width) continue;
        const x = Math.max(0, x0);
        const w = Math.min(width, x1) - x;
        if (w < 0.3) continue;
        const f = trace.fnByIndex.get(c.func);
        const name = f?.name || '?';
        const y = top + c.depth * LANE_ROW;
        ctx.globalAlpha = q && !name.toLowerCase().includes(q) ? 0.25 : 1;
        ctx.fillStyle = colorFor(f?.package || name);
        ctx.fillRect(x, y, Math.max(0.5, w - (w > 3 ? 1 : 0)), LANE_ROW - 1);
        const label = fitText(ctx, name, w - 4);
        if (label) {
          ctx.fillStyle = '#fff';
          ctx.fillText(label, x + 2, y + LANE_ROW / 2);
        }
      }
      ctx.globalAlpha = 1;
    }
  }

  function scheduleTimelineFetch(delay = 150) {
    trace.fetchGen++;
    clearTimeout(trace.fetchTimer);
    trace.fetchTimer = setTimeout(fetchTimeline, delay);
  }

  async function fetchTimeline() {
    const t = state.trace;
    if (!t || !trace.view || (!t.thread_info?.length && !structure.segment) || !$('panel-trace').classList.contains('active')) return;
    const gen = ++trace.fetchGen;
    const { start, end } = trace.view;
    const px = Math.max(100, Math.floor($('timeline-host').clientWidth || 1000));
    const s = Math.max(0, Math.floor(start)), e = Math.ceil(end);
    $('timeline-status').textContent = 'Loading…';
    let truncated = false;
    let minNs = 0;
    const threads = t.thread_info || [];
    const markers = async () => {
      if (!structure.segment) return false;
      const segment = structure.segment;
      const stream = structure.stream;
      const window = `&start=${s}&end=${e}&limit=2000`;
      const [regions, frames] = await Promise.all([
        segment.region_count ? api(structureUrl('regions') + window) : { items: [], total: 0 },
        stream ? api(structureUrl('frames') + window + `&min_ns=${Math.floor((e - s) / px)}`) : { items: [], total: 0 },
      ]);
      if (gen === trace.fetchGen && segment === structure.segment && stream === structure.stream) {
        structure.visibleFrames = frames.items;
        structure.visibleRegions = regions.items;
      }
      return regions.items.length < regions.total || frames.items.length < frames.total;
    };
    let timelineError;
    const [markersTruncated] = await Promise.all([markers().catch((err) => { timelineError = err.message; }), ...threads.map(async (th) => {
      if (th.end_ns < s || th.start_ns > e) {
        trace.lanes.set(th.index, { calls: [], maxDepth: trace.lanes.get(th.index)?.maxDepth ?? 0 });
        return;
      }
      try {
        const r = await api(traceUrl(`/api/trace/timeline?thread=${th.index}&start=${s}&end=${e}&px=${px}`));
        if (gen !== trace.fetchGen) return;
        // lanes only grow, so zooming does not make the layout jump
        let maxDepth = trace.lanes.get(th.index)?.maxDepth ?? 0;
        for (const c of r.calls) if (c.depth > maxDepth) maxDepth = c.depth;
        trace.lanes.set(th.index, { calls: r.calls, maxDepth });
        truncated = truncated || r.truncated;
        minNs = Math.max(minNs, r.min_ns);
      } catch (err) {
        timelineError = err.message;
      }
    })]);
    if (gen !== trace.fetchGen) return;
    $('timeline-status').textContent = timelineError ||
      `${fmtNs(start)} – ${fmtNs(end)}${threads.length ? ` · calls shorter than ${fmtNs(minNs)} hidden${truncated ? ', some left out' : ''}` : ''}${markersTruncated ? ' · zoom to see more markers' : ''} · scroll to zoom, drag to pan`;
    drawTimeline();
  }

  function timelineHit(event) {
    const canvas = $('timeline-canvas');
    const rect = canvas.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const lane = trace.laneLayout.find((l) => y >= l.y + LANE_HEAD && y < l.y + l.height);
    if (!lane || !trace.view) return null;
    const depth = Math.floor((y - lane.y - LANE_HEAD) / LANE_ROW);
    const { start, end } = trace.view;
    const ns = start + (x / rect.width) * (end - start);
    const slop = (2 / rect.width) * (end - start);
    const data = trace.lanes.get(lane.thread.index);
    const call = data?.calls.find((c) => c.depth === depth && ns >= c.start_ns - slop && ns <= c.start_ns + c.dur_ns + slop);
    return call ? { call, lane } : null;
  }

  function structureHit(event) {
    const rect = $('timeline-canvas').getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    return structure.timelineHits.find((bar) => x >= bar.x && x <= bar.x + bar.w && y >= bar.y && y < bar.y + LANE_ROW);
  }

  function setView(start, end, minSpan = 1000) {
    const total = Math.max(1, state.trace.total_ns);
    const span = Math.min(total, Math.max(minSpan, end - start));
    start = Math.min(Math.max(0, start), total - span);
    trace.view = { start, end: start + span };
    drawTimeline();
    scheduleTimelineFetch();
  }

  function wireTraceCanvases() {
    $('trace-process').addEventListener('change', (event) => {
      selectTraceSegment(state.trace.frame_segments.find((s) => s.segment === Number(event.currentTarget.value)));
    });
    $('trace-stream').addEventListener('change', (event) => {
      selectTraceStream(structure.segment.streams.find((s) => s.id === Number(event.currentTarget.value)));
    });
    $('trace-clear-region').addEventListener('click', () => selectTraceRegion(null));
    const flame = $('flame-canvas');
    flame.addEventListener('mousemove', (e) => {
      const bar = flameBarAt(e);
      if (!bar) return hideTip();
      const n = bar.node;
      showTip(e, `<code>${esc(n.name)}</code><br>${fmtNs(n.inclusive_ns)} inclusive · ${fmtNs(n.exclusive_ns)} self · ${fmtCount(n.calls)} calls` +
        (n.node === SMALLER ? '' : `<br><span class="muted">${n.file ? esc(`${n.file}:${n.line}`) + ' · ' : ''}click to zoom</span>`));
    });
    flame.addEventListener('mouseleave', hideTip);
    flame.addEventListener('click', (e) => {
      const bar = flameBarAt(e);
      if (!bar) return;
      if (bar.node.node !== SMALLER) selectTraceCall({ fn: nodeFn(bar.node), node: bar.node });
      zoomFlame(bar);
    });
    $('flame-reset-btn').addEventListener('click', () => {
      if (!trace.flameStack.length) return;
      trace.flameRoots = trace.flameStack[0].roots;
      trace.flameStack = [];
      drawFlame();
    });
    $('flame-up-btn').addEventListener('click', () => {
      const prev = trace.flameStack.pop();
      if (prev) { trace.flameRoots = prev.roots; drawFlame(); }
    });

    const tl = $('timeline-canvas');
    tl.addEventListener('wheel', (e) => {
      if (!state.trace || !trace.view) return;
      e.preventDefault();
      const rect = tl.getBoundingClientRect();
      const { start, end } = trace.view;
      const span = end - start;
      if (Math.abs(e.deltaX) > Math.abs(e.deltaY) || e.shiftKey) {
        const d = (e.shiftKey ? e.deltaY : e.deltaX) / rect.width * span;
        setView(start + d, end + d);
        return;
      }
      const at = start + ((e.clientX - rect.left) / rect.width) * span;
      const factor = Math.pow(1.0015, e.deltaY * (e.deltaMode === 1 ? 30 : 1));
      setView(at - (at - start) * factor, at + (end - at) * factor);
    }, { passive: false });
    tl.addEventListener('mousedown', (e) => {
      if (!trace.view) return;
      trace.drag = { x: e.clientX, view: { ...trace.view }, moved: false };
      tl.classList.add('dragging');
    });
    window.addEventListener('mousemove', (e) => {
      const d = trace.drag;
      if (!d) return;
      const dx = e.clientX - d.x;
      if (Math.abs(dx) > 3) d.moved = true;
      if (!d.moved) return;
      const span = d.view.end - d.view.start;
      const shift = (-dx / tl.getBoundingClientRect().width) * span;
      hideTip();
      setView(d.view.start + shift, d.view.end + shift);
    });
    window.addEventListener('mouseup', () => {
      if (trace.drag) setTimeout(() => { trace.drag = null; }, 0);
      tl.classList.remove('dragging');
    });
    tl.addEventListener('mousemove', (e) => {
      if (trace.drag?.moved) return;
      const span = structureHit(e);
      if (span) {
        return showTip(e, `<code>${esc(span.title)}</code><br>${fmtNs(span.item.end_ns - span.item.start_ns)}${span.item.complete ? '' : ' (incomplete)'}`);
      }
      const hit = timelineHit(e);
      if (!hit) return hideTip();
      const f = trace.fnByIndex.get(hit.call.func);
      showTip(e, `<code>${esc(f?.name || '?')}</code><br>${fmtNs(hit.call.dur_ns)}${hit.call.open ? '+ (had not returned)' : ''} at ${fmtNs(hit.call.start_ns)}` +
        (f?.file ? `<br><span class="muted">${esc(`${f.file}:${f.line}`)}</span>` : ''));
    });
    tl.addEventListener('mouseleave', hideTip);
    tl.addEventListener('click', (e) => {
      if (trace.drag?.moved) return;
      const span = structureHit(e);
      if (span) {
        if (span.kind === 'region') selectTraceRegion(span.item);
        else selectTraceFrame(span.item);
        return;
      }
      const hit = timelineHit(e);
      if (!hit) return;
      const f = trace.fnByIndex.get(hit.call.func);
      if (f) selectTraceCall({ fn: f, dur: hit.call.dur_ns, start: hit.call.start_ns, open: hit.call.open, thread: hit.lane.thread.name });
    });
    tl.addEventListener('dblclick', (e) => {
      const hit = timelineHit(e);
      if (!hit) return;
      const pad = hit.call.dur_ns * 0.1;
      setView(hit.call.start_ns - pad, hit.call.start_ns + hit.call.dur_ns + pad);
    });
    tl.addEventListener('keydown', (e) => {
      if (!trace.view) return;
      const { start, end } = trace.view;
      const span = end - start;
      const keys = { ArrowLeft: [-0.2, -0.2], ArrowRight: [0.2, 0.2], '+': [0.2, -0.2], '=': [0.2, -0.2], '-': [-0.25, 0.25] };
      const k = keys[e.key];
      if (!k) return;
      e.preventDefault();
      setView(start + k[0] * span, end + k[1] * span);
    });
    $('timeline-reset-btn').addEventListener('click', () => {
      if (state.trace) setView(0, state.trace.total_ns);
    });

    $('trace-search').addEventListener('input', () => { renderFunctions(); drawTrace(); });
    $('functions-wrap').addEventListener('click', (e) => {
      const th = e.target.closest('th[data-sort]');
      if (th) {
        const key = th.dataset.sort;
        trace.sort = { key, desc: trace.sort.key === key ? !trace.sort.desc : !['name', 'package'].includes(key) };
        renderFunctions();
        return;
      }
      const row = e.target.closest('tr[data-index]');
      if (row) selectTraceCall({ fn: trace.fnByIndex.get(Number(row.dataset.index)) });
    });
    $('functions-wrap').addEventListener('keydown', (e) => {
      const row = e.target.closest('tr[data-index]');
      if (row && (e.key === 'Enter' || e.key === ' ')) {
        e.preventDefault();
        selectTraceCall({ fn: trace.fnByIndex.get(Number(row.dataset.index)) });
      }
    });
    let resizeTimer = 0;
    window.addEventListener('resize', () => {
      clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => { drawTrace(); scheduleTimelineFetch(); }, 100);
    });
  }

  // --- Bootstrap & Live Reload --------------------------------------------------------------
  function loadGraph() {
    const startingEpoch = ++epoch;
    const current = ticket('graph');
    diffRunId++;
    const flowSymbol = state.flow?.symbol_id || $('flow-symbol-input').dataset?.id || $('flow-symbol-input').value;
    state.graphLoading = true;
    state.graphError = null;
    state.graph = state.flow = state.diff = state.slice = state.errors = state.coverage = null;
    state.coverageError = '';
    state.sourceCache.clear();
    clear(['arch-stats', 'analysis-status', 'arch-svg-host', 'arch-detail', 'hotspots-wrap', 'hotspots-more', 'arch-legend',
      'call-svg-host', 'call-limit', 'call-symbol-meta', 'call-editor-links', 'call-source-view', 'call-outline-host',
      'types-list', 'type-limit', 'types-svg-host', 'diff-stats', 'diff-changes-wrap',
      'diff-blast-wrap', 'diff-clusters', 'diff-source', 'cfg-svg-host', 'ownership-wrap',
      'flow-source-view', 'flow-locals', 'errors-svg-host', 'errors-limit', 'errors-table-wrap', 'search-modal']);
    // a zoom chosen for one scope's map does not fit another's
    state.archZoom = null;
    $('rev-pill').textContent = 'Refreshing…';
    $('call-source-title').textContent = 'Source';
    $('flow-source-title').textContent = 'Source';
    $('slice-status').textContent = '';
    if (state.diffRef) {
      beginDiff(`Refreshing the workspace for diff against ${state.diffRef}…`);
    } else {
      state.diffLoading = false;
      setDiffButton(false);
      setDiffError('');
      $('diff-status').textContent = 'Compute a diff for the current saved revision and scope.';
    }
    renderCoverage();
    const run = (async () => {
      try {
        const before = await api('/api/revision');
        const g = await api(`/api/graph?scope=${state.scope}`);
        const after = await api('/api/revision');
        if (!current()) return;
        if (before.process_id !== after.process_id || after.revision !== g.revision) {
          $('rev-pill').textContent = 'Workspace changed during refresh';
          return;
        }
        state.graph = g;
        state.revision = g.revision;
        state.processId = after.process_id;
        state.symbolIndex = buildSymbolIndex(g);
        state.searchIndex = buildSymbolIndex(g, null);
        state.callOutline = null;
        renderArch();
        renderTypes();
        if (state.callSymbol) {
          // Keep the focus across edits: the same id, else the same qualified name (an `#n`
          // suffix can shift), else the entry point with a note.
          let id = state.callSymbol;
          if (!symMap().has(id)) {
            const same = g.symbols.find((s) => s.qualified === state.callQualified && FN_KINDS.includes(s.kind));
            if (same) id = same.id;
            else {
              state.callNotice = `${state.callQualified || id} is not in the saved revision any more, so this shows the entry point.`;
              id = defaultCallSymbol(g);
            }
          }
          if (id) selectCallSymbol(id, { push: false });
        }
        if (flowSymbol && g.symbols.some((s) => s.id === flowSymbol)) loadFlow(flowSymbol);
        if ($('flow-sub-errors').style.display !== 'none') loadErrorFlow();
      } catch (err) {
        if (current()) {
          state.graphError = err.message;
          $('rev-pill').textContent = `Graph unavailable: ${err.message}`;
          if (state.diffRef) {
            diffRunId++;
            failDiff(`Cannot compute a diff: ${err.message}`);
          }
        }
        return;
      }
      if (state.hasCoverage) {
        try {
          const coverage = await atRevision(`/api/coverage?scope=${state.scope}`);
          if (!current()) return;
          state.coverage = coverage;
          // shown as soon as it is loaded; the header's toggle turns the marks off
          if (!state.coverageShown) {
            state.coverageShown = true;
            $('coverage-toggle').checked = true;
          }
        } catch (err) {
          if (!current()) return;
          state.coverageError = err.message;
        }
        refreshCoverageViews();
      }
      if (current() && state.graph && state.diffRef) loadDiff(state.diffRef);
    })();
    currentGraphLoad = run;
    return run.finally(() => {
      if (currentGraphLoad === run) currentGraphLoad = null;
      if (epoch === startingEpoch) state.graphLoading = false;
    });
  }

  /** Redraws what shows coverage: the map and its tables, the source panes, the summary. */
  function refreshCoverageViews() {
    if (state.graph) renderArch();
    renderCoverage();
    if (state.graph && state.callSymbol) selectCallSymbol(state.callSymbol, { push: false });
    renderFlow();
    const open = state.diff?.symbol_changes.find((change) => change.id === state.diffChange);
    if (open && $('diff-source').innerHTML) openChange(open, state.diff);
  }

  async function init() {
    try {
      const meta = await api('/api/meta');
      state.root = meta.root || '';
      state.hasCoverage = meta.has_coverage;
      if (!trace.active && meta.active_trace) showTrace(meta.active_trace);
      if (meta.scope) { state.scope = meta.scope; $('scope-select').value = meta.scope; }
      if (meta.diff_ref) $('diff-ref-input').value = meta.diff_ref;
      try { state.callView = globalThis.localStorage?.getItem('ebe-inspect:call-view') === 'outline' ? 'outline' : 'graph'; } catch { /* storage unavailable */ }
      await loadGraph();
      const fromHash = hashSymbol();
      if (fromHash && state.graph) {
        await selectCallSymbol(fromHash, { push: false });
        switchTab('calls');
      }
      setCallView(state.callView);
      renderTrace();
      if (meta.diff_ref && state.graph) loadDiff(meta.diff_ref);
    } catch (err) {
      $('project-name').textContent = err.message;
    }
    async function poll() {
      try {
        const startingEpoch = epoch;
        const result = await api('/api/revision');
        $('live-dot').classList.remove('stale');
        if (state.graph) $('rev-pill').textContent = `Saved revision ${state.revision}`;
        if (epoch === startingEpoch && (!state.graph || result.revision !== state.revision || result.process_id !== state.processId)) await loadGraph();
      } catch {
        $('live-dot').classList.add('stale');
        $('rev-pill').textContent = `Disconnected · last saved revision ${state.revision}`;
      } finally {
        setTimeout(poll, 1500);
      }
    }
    setTimeout(poll, 1500);
  }

  // --- Event wiring -------------------------------------------------------------------------
  document.querySelectorAll('.tab').forEach((btn) => btn.addEventListener('click', () => switchTab(btn.dataset.tab)));
  $('scope-select').addEventListener('change', (e) => { state.scope = e.target.value; loadGraph(); });
  $('coverage-toggle').addEventListener('change', refreshCoverageViews);
  // Package map: filter, zoom and pan
  $('arch-filter').addEventListener('input', (e) => { state.archFilter = e.target.value; renderArch(); });
  $('arch-filter').addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || !state.graph) return;
    const first = state.graph.packages.find((p) => archMatches(state.graph)?.has(p.path));
    if (first) { selectPackage(first.path); scrollToPackage(first.path); }
  });
  $('arch-zoom-in').addEventListener('click', () => setArchZoom(archScale() * 1.25));
  $('arch-zoom-out').addEventListener('click', () => setArchZoom(archScale() / 1.25));
  $('arch-zoom-fit').addEventListener('click', () => setArchZoom(null));
  $('arch-zoom-full').addEventListener('click', () => setArchZoom(1));
  {
    const host = $('arch-svg-host');
    // a pinch, or the wheel with Ctrl or Cmd, zooms at the pointer; a plain wheel scrolls
    host.addEventListener('wheel', (e) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const rect = host.getBoundingClientRect();
      setArchZoom(archScale() * Math.pow(1.0025, -e.deltaY * (e.deltaMode === 1 ? 30 : 1)), e.clientX - rect.left, e.clientY - rect.top);
    }, { passive: false });
    let drag = null;
    host.addEventListener('mousedown', (e) => {
      if (e.button !== 0) return;
      drag = { x: e.clientX, y: e.clientY, left: host.scrollLeft, top: host.scrollTop, moved: false };
    });
    window.addEventListener('mousemove', (e) => {
      if (!drag) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      if (Math.abs(dx) + Math.abs(dy) > 4) drag.moved = true;
      if (!drag.moved) return;
      host.classList.add('dragging');
      host.scrollLeft = drag.left - dx;
      host.scrollTop = drag.top - dy;
    });
    window.addEventListener('mouseup', (e) => {
      const moved = drag?.moved;
      drag = null;
      host.classList.remove('dragging');
      // the click that ends a drag is not a click on a package
      if (moved && e.target instanceof Node && host.contains(e.target)) host.addEventListener('click', (click) => click.stopPropagation(), { capture: true, once: true });
    });
  }
  const hotAction = (e) => {
    const th = e.target.closest('th[data-hot-sort]');
    if (th) return sortHotspots(th.dataset.hotSort);
    const row = e.target.closest('tr[data-sym]');
    if (row) { selectCallSymbol(row.dataset.sym); switchTab('calls'); }
  };
  $('hotspots-wrap').addEventListener('click', hotAction);
  $('hotspots-wrap').addEventListener('keydown', (e) => {
    if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); hotAction(e); }
  });
  $('hotspots-more').addEventListener('click', (e) => {
    const more = e.target.closest('[data-hot-more]');
    if (more) showMoreHotspots(more.dataset.hotMore);
  });
  createSymbolPicker($('call-symbol-input'), $('call-symbol-list'), (id) => selectCallSymbol(id));
  createSymbolPicker($('flow-symbol-input'), $('flow-symbol-list'), (id) => loadFlow(id));
  ['call-depth', ...Object.keys(KIND_FILTERS), 'filter-hide-tests', 'filter-core'].forEach((id) =>
    $(id).addEventListener('input', () => {
      renderCallGraph();
      if (state.callView === 'outline') renderOutline();
    })
  );
  document.querySelectorAll('.view-btn').forEach((btn) => btn.addEventListener('click', () => setCallView(btn.dataset.view)));
  window.addEventListener('popstate', () => {
    const id = hashSymbol();
    if (id && state.graph) {
      selectCallSymbol(id, { push: false });
      switchTab('calls');
    }
  });
  $('open-flow-from-call').addEventListener('click', () => {
    if (state.callSymbol) { switchTab('flow'); loadFlow(state.callSymbol); }
  });
  ['type-filter', 'type-only-drop', 'type-only-copy', 'type-only-reflect'].forEach((id) =>
    $(id).addEventListener('input', renderTypes)
  );
  $('diff-run-btn').addEventListener('click', () => loadDiff($('diff-ref-input').value.trim() || 'HEAD~1'));
  $('diff-ref-input').addEventListener('keydown', (e) => {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    loadDiff($('diff-ref-input').value.trim() || 'HEAD~1');
  });
  $('diff-show-cosmetic').addEventListener('change', renderDiff);
  $('flow-load-btn').addEventListener('click', () => loadFlow($('flow-symbol-input').dataset.id || $('flow-symbol-input').value.trim()));
  $('slice-clear-btn').addEventListener('click', () => { ticket('slice'); state.slice = null; $('slice-status').textContent = 'Slice cleared'; renderFlow(); });
  $('trace-file').addEventListener('change', updateTracePicker);
  $('trace-load').addEventListener('click', requestTrace);
  $('trace-refresh').addEventListener('click', refreshTraces);
  wireTraceCanvases();

  document.querySelectorAll('.seg-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('.seg-btn').forEach((b) => b.classList.toggle('active', b === btn));
      const sub = btn.dataset.sub;
      $('flow-sub-cfg').style.display = sub === 'cfg' ? '' : 'none';
      $('flow-sub-errors').style.display = sub === 'errors' ? '' : 'none';
      if (sub === 'errors') loadErrorFlow();
    });
  });

  // Global search box (`/`)
  const searchBox = $('global-search');
  const dropdown = $('search-modal');
  window.addEventListener('keydown', (e) => {
    if (e.key === '/' && document.activeElement !== searchBox && document.activeElement.tagName !== 'INPUT') {
      e.preventDefault();
      searchBox.focus();
    } else if (e.key === 'Escape') {
      dropdown.style.display = 'none';
    }
  });
  searchBox.addEventListener('input', () => {
    const q = searchBox.value.trim();
    if (!q || !state.graph) { dropdown.style.display = 'none'; return; }
    const hits = rankSymbols(state.searchIndex, q).slice(0, 15).map((row) => row.item.sym);
    if (!hits.length) { dropdown.style.display = 'none'; return; }
    dropdown.innerHTML = hits.map((s) => `<div class="search-item" data-id="${esc(s.id)}"><code>${esc(s.qualified)}</code><span class="badge">${esc(s.kind)}</span></div>`).join('');
    dropdown.style.display = 'block';
    dropdown.querySelectorAll('.search-item').forEach((item) => {
      activate(item, () => {
        dropdown.style.display = 'none';
        searchBox.value = '';
        const sym = symMap().get(item.dataset.id);
        if (sym && ['struct', 'enum', 'trait'].includes(sym.kind)) {
          $('type-filter').value = sym.qualified;
          switchTab('types');
          return;
        }
        selectCallSymbol(item.dataset.id);
        switchTab('calls');
      });
    });
  });

  init();
})();
