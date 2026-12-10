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
  };

  const $ = (id) => document.getElementById(id);
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const pkgLabel = (p) => (p ? p : 'root');

  async function api(url) {
    const res = await fetch(url);
    if (!res.ok) throw new Error(await res.text());
    return res.json();
  }

  let epoch = 0;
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

    const useCov = $('coverage-toggle').checked && state.coverage;
    const pkgCovRatio = (pkgPath) => {
      if (!useCov) return null;
      const syms = g.symbols.filter((s) => s.package === pkgPath && !s.is_test
        && (s.kind === 'fn' || s.kind === 'method') && Object.hasOwn(state.coverage.symbol_hits, s.id));
      if (!syms.length) return null;
      const hit = syms.filter((s) => (state.coverage.symbol_hits[s.id] || 0) > 0).length;
      return hit / syms.length;
    };

    let edgesSvg = '';
    for (const e of g.package_edges) {
      const a = pos.get(e.from), b = pos.get(e.to);
      if (!a || !b) continue;
      const x1 = a.x + boxW / 2, y1 = a.y + boxH;
      const x2 = b.x + boxW / 2, y2 = b.y;
      const midY = (y1 + y2) / 2;
      const stroke = e.violates_rule || e.in_cycle ? '#f85149' : '#58a6ff66';
      const dash = e.violates_rule || e.in_cycle ? 'stroke-dasharray="5,4"' : '';
      edgesSvg += `<path d="M${x1},${y1} C${x1},${midY} ${x2},${midY} ${x2},${y2}" fill="none" stroke="${stroke}" stroke-width="${e.violates_rule ? 2.2 : 1.5}" ${dash} marker-end="url(#arrow)" />`;
    }

    let nodesSvg = '';
    for (const [path, { x, y, pkg }] of pos.entries()) {
      const selected = state.selectedPkg === path;
      let fill = '#161b22';
      const cov = pkgCovRatio(path);
      if (cov !== null) {
        fill = cov > 0.7 ? '#123524' : cov > 0.2 ? '#3b2e10' : '#3a161a';
      }
      const stroke = pkg.in_cycle ? '#f85149' : selected ? '#58a6ff' : '#30363d';
      const sw = selected || pkg.in_cycle ? 2.2 : 1.2;
      nodesSvg += `
        <g class="node-box" data-pkg="${esc(path)}">
          <rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="7" fill="${fill}" stroke="${stroke}" stroke-width="${sw}" />
          <text x="${x + 10}" y="${y + 21}" fill="#e6edf3" font-size="12" font-weight="600" font-family="ui-monospace,monospace">${esc(pkgLabel(path).slice(0, 20))}</text>
          <text x="${x + 10}" y="${y + 39}" fill="#8b949e" font-size="11">${pkg.files}f · ${pkg.symbols}s · cc ${pkg.total_complexity}${pkg.has_unchecked ? ' · ⚠' : ''}</text>
        </g>`;
    }

    $('arch-svg-host').innerHTML = `
      <svg width="${svgW}" height="${svgH}" viewBox="0 0 ${svgW} ${svgH}">
        <defs><marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="#58a6ffaa"/></marker></defs>
        ${edgesSvg}${nodesSvg}
      </svg>`;

    $('arch-svg-host').querySelectorAll('[data-pkg]').forEach((el) => {
      activate(el, () => {
        state.selectedPkg = el.dataset.pkg;
        renderArch();
        renderPkgDetail(el.dataset.pkg);
      });
    });

    // Hotspots table
    const rows = m.hotspots.slice(0, 20).map((h) => `
      <tr class="clickable" data-sym="${esc(h.symbol_id)}">
        <td><strong>${h.score}</strong></td>
        <td><code>${esc(h.qualified)}</code></td>
        <td>${h.cyclomatic}</td>
        <td>${h.fan_in}</td>
        <td>${h.fan_out}</td>
        <td>${h.lines}</td>
        <td class="muted">${esc(h.file)}:${h.start_line}</td>
      </tr>`).join('');
    $('hotspots-wrap').innerHTML = `<table><thead><tr><th>Score</th><th>Symbol</th><th>CC</th><th>In</th><th>Out</th><th>Lines</th><th>Location</th></tr></thead><tbody>${rows}</tbody></table>`;
    $('hotspots-wrap').querySelectorAll('[data-sym]').forEach((tr) => {
      activate(tr, () => {
        selectCallSymbol(tr.dataset.sym);
        switchTab('calls');
      });
    });

    if (state.selectedPkg !== null) renderPkgDetail(state.selectedPkg);
    else if (g.violations.length > 0) {
      $('arch-detail').innerHTML = `<div class="card-header"><h3>Rule Violations (${g.violations.length})</h3></div>` +
        g.violations.map((v) => `<div style="margin-bottom:8px"><span class="badge red">${esc(v.rule)}</span> ${esc(v.message)}</div>`).join('');
    }
  }

  function renderPkgDetail(pkgPath) {
    const g = state.graph;
    const pkg = g.packages.find((p) => p.path === pkgPath);
    if (!pkg) return;
    const syms = g.symbols.filter((s) => s.package === pkgPath && !s.is_test);
    const outEdges = g.package_edges.filter((e) => e.from === pkgPath);
    const inEdges = g.package_edges.filter((e) => e.to === pkgPath);
    const viols = g.violations.filter((v) => v.from === pkgPath || v.to === pkgPath);

    $('arch-detail').innerHTML = `
      <div class="card-header">
        <h3>Package: <code>${esc(pkgLabel(pkgPath))}</code></h3>
        <span class="pill">layer ${pkg.layer}</span>
      </div>
      ${pkg.doc ? `<p class="muted">${esc(pkg.doc.slice(0, 240))}</p>` : ''}
      <div class="meta-badges">
        <span class="badge">${pkg.files} files</span>
        <span class="badge">${pkg.lines} lines</span>
        <span class="badge">fan-in ${pkg.fan_in}</span>
        <span class="badge">fan-out ${pkg.fan_out}</span>
        ${pkg.in_cycle ? '<span class="badge red">in cycle</span>' : ''}
        ${pkg.has_unchecked ? '<span class="badge amber">unchecked</span>' : ''}
      </div>
      ${viols.length ? `<div style="margin:8px 0">${viols.map((v) => `<div><span class="badge red">${esc(v.rule)}</span> ${esc(v.message)}</div>`).join('')}</div>` : ''}
      <div class="muted" style="margin:8px 0 4px">Depends on: ${outEdges.map((e) => `<code>${esc(pkgLabel(e.to))}</code>`).join(', ') || 'none'}</div>
      <div class="muted" style="margin-bottom:10px">Used by: ${inEdges.map((e) => `<code>${esc(pkgLabel(e.from))}</code>`).join(', ') || 'none'}</div>
      <div class="table-wrap">
        <table><thead><tr><th>Kind</th><th>Symbol</th><th>CC</th><th>In/Out</th></tr></thead><tbody>
          ${syms.map((s) => `<tr class="clickable" data-sym="${esc(s.id)}">
            <td><span class="badge">${esc(s.kind)}</span></td>
            <td><code>${esc(s.name)}</code></td>
            <td>${s.cyclomatic || '-'}</td>
            <td>${s.fan_in}/${s.fan_out}</td>
          </tr>`).join('')}
        </tbody></table>
      </div>`;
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
    $('call-trail').innerHTML = items.map((id) => {
      const s = map.get(id);
      return id === state.callSymbol
        ? `<strong title="${esc(s.qualified)}">${esc(shortName(s))}</strong>`
        : `<button class="trail-link" data-id="${esc(id)}" title="${esc(s.qualified)}">${esc(shortName(s))}</button>`;
    }).join('<span class="trail-sep" aria-hidden="true">›</span>');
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
    $('call-symbol-meta').innerHTML = `
      <span class="badge blue">${esc(sym.kind)}</span>
      <span class="badge">cc ${sym.cyclomatic}</span>
      <span class="badge">fan-in ${sym.fan_in}</span>
      <span class="badge">fan-out ${sym.fan_out}</span>
      ${sym.has_unchecked ? '<span class="badge amber">unchecked</span>' : ''}
      ${sym.returns_result ? '<span class="badge purple">fallible</span>' : ''}
      ${sym.is_entry ? '<span class="badge green">entry</span>' : ''}
    `;
    try {
      const text = await getSource(sym.file);
      if (!current()) return;
      renderSource($('call-source-view'), text, sym.start_line, sym.end_line);
      const lines = (state.graph.call_edges || []).filter((e) => e.from === id).map((e) => e.line);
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

  function callFilters() {
    const allowed = new Set();
    if ($('filter-direct').checked) allowed.add('direct');
    if ($('filter-trait').checked) allowed.add('trait_dispatch');
    if ($('filter-extern').checked) allowed.add('extern_c');
    if ($('filter-glue').checked) allowed.add('derived_glue');
    if ($('filter-indirect').checked) allowed.add('closure_or_dyn');
    return {
      allowed,
      maxDepth: Number($('call-depth').value),
      hideTests: $('filter-hide-tests').checked,
      core: $('filter-core').checked,
    };
  }

  /**
   * Callers and callees of `focusId` up to `f.maxDepth` hops, by side. Each node keeps its hop
   * and its order in its column: callees in the order the calls are written, callers by package
   * and name. Calls with no symbol become one `site:` node per call site next to the focus.
   */
  function callNeighborhood(g, focusId, f) {
    const map = symMap();
    // Calls outside the scope stay (tagged), except calls into core unless asked for.
    const keep = (id) => (map.has(id) ? !(f.hideTests && map.get(id).is_test) : !isPseudo(id) && (f.core || scopeTag(id) !== 'core'));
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
            if (id === focusId || nodes.has(id) || !keep(id)) continue;
            nodes.set(id, { id, depth, parent: from, external: !map.has(id) });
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
      const key = `${e.from}\u0000${to}`;
      const site = sites.get(key) || { from: e.from, to, count: 0, lines: [], loop: false, conditional: true, closure: false };
      site.count++;
      site.lines.push(e.line);
      site.loop ||= (e.loop_depth || 0) > 0;
      site.conditional &&= !!e.conditional;
      site.closure ||= !!e.in_closure;
      sites.set(key, site);
    }
    return { callers, callees, sites, recursive: sites.has(`${focusId}\u0000${focusId}`) };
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
        sub = `${pkgLabel(s.package)} · hop ${n.depth}${both.has(n.id) ? ' · ⟲ cycle' : ''}${sites.has(`${n.id}\u0000${n.id}`) ? ' · ↺' : ''}`;
        title = `${s.qualified}\n${s.signature}\n${s.file}:${s.start_line}`;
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
      const y1 = a.y + a.h / 2, y2 = b.y + b.h / 2;
      const cls = `cg-edge${site.conditional ? ' conditional' : ''}${site.loop ? ' loop' : ''}`;
      const tip = `${site.count} call site${site.count > 1 ? 's' : ''}: line ${site.lines.join(', ')}`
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
      const marks = `${site.loop ? '↻' : ''}${site.count > 1 ? ` ×${site.count}` : ''}`.trim();
      edgesSvg += `<g class="${cls}"><title>${esc(tip)}</title><path d="${d}" marker-end="url(#call-arrow)"/>`
        + (marks ? `<text class="cg-mark" x="${lx}" y="${ly}" text-anchor="middle">${esc(marks)}</text>` : '') + '</g>';
    };
    for (const site of sites.values()) {
      if (site.from === site.to) continue;
      const inA = posIn.get(site.from), inB = posIn.get(site.to);
      const outA = posOut.get(site.from), outB = posOut.get(site.to);
      if (outA && outB) drawEdge(site, outA, outB);
      if (inA && inB && !(outA && outB && inA === outA && inB === outB)) drawEdge(site, inA, inB);
    }

    const calleeCount = [...callees.values()].filter((n) => !n.pseudo).length;
    nodesSvg += `<g class="cg-node focus" data-call-id="${esc(focus.id)}" data-key="${esc(focus.id)}" transform="translate(${focusX},${focusY})">`
      + `<title>${esc(`${focus.qualified}\n${focus.signature}`)}</title><rect width="${boxW}" height="${FOCUS_H}" rx="8"/>`
      + `<text class="cg-name" x="10" y="22">${esc(fit(shortName(focus)))}</text>`
      + `<text class="cg-sub" x="10" y="40">${esc(`${callers.size} callers · ${calleeCount} callees · cc ${focus.cyclomatic}${recursive ? ' · ↺ recursive' : ''}`)}</text></g>`;

    const notes = [];
    if (state.callNotice) notes.push(state.callNotice);
    notes.push(hidden ? `${hidden} more nodes are hidden. Lower the depth or refocus to see them.`
      : '↻ in a loop · dashed: only in a branch · ×N call sites');
    $('call-limit').textContent = notes.join(' ');
    $('call-svg-host').innerHTML = `<svg width="${svgW}" height="${svgH}" viewBox="0 0 ${svgW} ${svgH}">`
      + '<defs><marker id="call-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10z"/></marker></defs>'
      + `${edgesSvg}${nodesSvg}</svg>`;

    const focusLines = (key) => {
      let n = callees.get(key);
      while (n && n.parent !== focus.id) n = callees.get(n.parent);
      if (!n) return [];
      return sites.get(`${focus.id}\u0000${n.id}`)?.lines || [];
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
        if (!f.allowed.has(n.call_kind)) continue;
        if (!n.in_scope && !f.core && scopeTag(n.target) === 'core') { counts.hiddenCore++; continue; }
        if (f.hideTests && map.get(n.target)?.is_test) continue;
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
      if (n.call_kind === 'trait_dispatch') tags.push('<span class="badge purple">trait</span>');
      if (n.call_kind === 'extern_c') tags.push('<span class="badge amber">extern</span>');
      if (!n.in_scope) tags.push(`<span class="badge">${scopeTag(n.target)}</span>`);
      const pseudo = n.call_kind === 'closure_or_dyn' || n.call_kind === 'derived_glue';
      const name = s
        ? `<button class="ol-name" data-call-id="${esc(n.target)}" title="${esc(s.qualified)}">${esc(shortName(s))}</button>`
        : `<span class="ol-name ext" title="${esc(n.target_qualified)}">${esc(n.target_qualified)}</span>`;
      return `<li class="ol-call${pseudo ? ' dim' : ''}" role="treeitem" data-line="${n.line}">${name}${tags.join('')}${line}</li>`;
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
    const counts = { hiddenCore: 0 };
    const nodes = filterOutline(o.nodes, callFilters(), counts);
    const more = counts.hiddenCore
      ? `<p class="muted ol-foot">${counts.hiddenCore} calls into core (such as formatting and printing) are hidden. <button class="btn" id="ol-show-core">Show them</button></p>`
      : '';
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

  function renderSource(el, text, hlStart, hlEnd, slice, selectLocal, occurrences = []) {
    const lines = text.split('\n');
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
      return `<div class="${cls}" data-line="${ln}"><span class="src-ln">${ln}</span><span>${content}</span></div>`;
    }).join('');
    el.innerHTML = html;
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

    const visible = types.slice(0, 28);
    const idSet = new Set(visible.map((t) => t.id));
    const cols = 3, boxW = 190, boxH = 44, gapX = 36, gapY = 24;
    const svgW = Math.max(660, cols * (boxW + gapX) + 40);
    const rows = Math.ceil(visible.length / cols);
    const svgH = Math.max(220, rows * (boxH + gapY) + 40);
    const pos = new Map();
    visible.forEach((t, i) => {
      pos.set(t.id, { x: 20 + (i % cols) * (boxW + gapX), y: 20 + Math.floor(i / cols) * (boxH + gapY), t });
    });
    let svg = '';
    for (const e of g.type_edges) {
      if (!idSet.has(e.from) || !idSet.has(e.to)) continue;
      if (e.kind !== 'field_contains' && e.kind !== 'variant_contains' && e.kind !== 'trait_impl') continue;
      const a = pos.get(e.from), b = pos.get(e.to);
      const stroke = e.kind === 'trait_impl' ? '#bc8cffaa' : '#58a6ff88';
      const dash = e.kind === 'trait_impl' ? 'stroke-dasharray="4,3"' : '';
      svg += `<line x1="${a.x + boxW/2}" y1="${a.y + boxH/2}" x2="${b.x + boxW/2}" y2="${b.y + boxH/2}" stroke="${stroke}" stroke-width="1.3" ${dash}/>`;
    }
    for (const { x, y, t } of pos.values()) {
      const stroke = t.kind === 'trait' ? '#bc8cff' : t.needs_drop ? '#d29922' : '#30363d';
      svg += `<g class="node-box"><rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="6" fill="#161b22" stroke="${stroke}" stroke-width="1.4"/>
        <text x="${x+8}" y="${y+18}" fill="#e6edf3" font-size="11" font-family="ui-monospace,monospace">${esc(t.name.slice(0, 24))}</text>
        <text x="${x+8}" y="${y+34}" fill="#8b949e" font-size="10">${esc(t.kind)}${t.is_copy ? ' · copy' : ''}${t.needs_drop ? ' · drop' : ''}</text></g>`;
    }
    $('type-limit').textContent = types.length > visible.length ? `Diagram shows ${visible.length} of ${types.length}. Filter to see specific types.` : '';
    $('types-svg-host').innerHTML = `<svg width="${svgW}" height="${svgH}" viewBox="0 0 ${svgW} ${svgH}">${svg}</svg>`;
  }

  // --- 4. Semantic Diff ---------------------------------------------------------------------
  function clear(ids) {
    for (const id of ids) $(id).replaceChildren();
  }

  async function loadDiff(baseRef) {
    const current = ticket('diff');
    state.diff = null;
    clear(['diff-stats', 'diff-changes-wrap', 'diff-blast-wrap', 'diff-clusters', 'diff-source']);
    $('diff-status').textContent = `Computing diff against ${baseRef}…`;
    try {
      const diff = await atRevision(`/api/diff?base=${encodeURIComponent(baseRef)}&scope=${state.scope}`);
      if (!current()) return;
      if (diff.head_revision !== state.revision) throw new Error('The saved revision changed. Run the diff again.');
      state.diff = diff;
      const review = JSON.stringify([diff.base_commit, diff.head_revision, diff.scope, diff.symbol_changes]);
      if (state.reviewKey !== review) state.reviewedClusters.clear();
      state.reviewKey = review;
      $('diff-status').textContent = `${diff.base_ref} (${diff.base_commit.slice(0, 12)}) → saved revision ${diff.head_revision}. Impact follows resolved static calls · ${diff.unresolved_calls} indirect or trait-dispatch sites across both snapshots.`;
      renderDiff();
    } catch (err) {
      if (current()) $('diff-status').textContent = err.message;
    }
  }

  async function openChange(change, diff) {
    if (change.change !== 'removed') {
      selectCallSymbol(change.id);
      switchTab('calls');
      return;
    }
    const current = ticket('diff-source');
    const host = $('diff-source');
    host.textContent = `Loading ${change.file} from ${diff.base_commit.slice(0, 12)}…`;
    try {
      const url = `/api/source?file=${encodeURIComponent(change.file)}&base_commit=${encodeURIComponent(diff.base_commit)}`;
      const { contents } = await api(url);
      if (!current() || state.diff !== diff) return;
      host.innerHTML = `<h3>${esc(change.file)} at ${esc(diff.base_commit.slice(0, 12))}</h3><div class="source-view"></div>`;
      renderSource(host.lastElementChild, contents, change.line, change.line);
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
    $('diff-changes-wrap').innerHTML = `<table><thead><tr><th>Change</th><th>Symbol</th><th>CC Δ</th><th>Calls Δ</th><th>Location</th></tr></thead><tbody>` +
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
    // Layout CFG blocks in a clean 2-column or topological grid
    const boxW = 240, boxH = 74, gapX = 48, gapY = 36;
    const cols = Math.min(3, Math.max(1, Math.ceil(Math.sqrt(f.blocks.length))));
    const rows = Math.ceil(f.blocks.length / cols);
    const svgW = Math.max(560, cols * (boxW + gapX) + 40);
    const svgH = Math.max(240, rows * (boxH + gapY) + 48);
    const pos = new Map();
    f.blocks.forEach((b, idx) => {
      pos.set(b.id, { x: 24 + (idx % cols) * (boxW + gapX), y: 24 + Math.floor(idx / cols) * (boxH + gapY), b });
    });
    const sliceBlocks = new Set(state.slice?.blocks || []);

    let edgesSvg = '';
    for (const e of f.edges) {
      const a = pos.get(e.from), b = pos.get(e.to);
      if (!a || !b) continue;
      const x1 = a.x + boxW / 2, y1 = a.y + boxH;
      const x2 = b.x + boxW / 2, y2 = b.y;
      const stroke = e.kind === 'loop_back' ? '#d29922' : e.kind === 'drop_cleanup' ? '#8b949e' : e.kind === 'branch_false' ? '#f85149aa' : '#58a6ffaa';
      const dash = e.kind === 'drop_cleanup' ? 'stroke-dasharray="4,3"' : '';
      const ctrlX = e.kind === 'loop_back' ? Math.max(x1, x2) + 60 : (x1 + x2) / 2;
      edgesSvg += `<path d="M${x1},${y1} Q${ctrlX},${(y1 + y2) / 2} ${x2},${y2}" fill="none" stroke="${stroke}" stroke-width="1.5" ${dash} marker-end="url(#cfg-arrow)"/>`;
    }

    let nodesSvg = '';
    for (const { x, y, b } of pos.values()) {
      const dim = state.slice && !sliceBlocks.has(b.id) ? 'opacity="0.28"' : '';
      const stroke = b.is_loop_header ? '#d29922' : b.is_diverging ? '#f85149' : b.is_cleanup ? '#8b949e' : '#30363d';
      const dash = b.is_cleanup ? 'stroke-dasharray="4,3"' : '';
      const line1 = `bb${b.id} · L${b.start_line}${b.end_line > b.start_line ? '-' + b.end_line : ''}${b.is_loop_header ? ' [loop]' : ''}${b.is_cleanup ? ' [drop]' : ''}`;
      const line2 = (b.summary[0] || '').slice(0, 32);
      const line3 = b.terminator.slice(0, 34);
      nodesSvg += `<g ${dim}>
        <rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="6" fill="#161b22" stroke="${stroke}" stroke-width="1.5" ${dash}/>
        <text x="${x + 8}" y="${y + 18}" fill="#58a6ff" font-size="11" font-weight="600" font-family="ui-monospace,monospace">${esc(line1)}</text>
        <text x="${x + 8}" y="${y + 38}" fill="#e6edf3" font-size="10.5" font-family="ui-monospace,monospace">${esc(line2)}</text>
        <text x="${x + 8}" y="${y + 58}" fill="#8b949e" font-size="10.5" font-family="ui-monospace,monospace">${esc(line3)}</text>
      </g>`;
    }
    $('cfg-svg-host').innerHTML = `<svg width="${svgW}" height="${svgH}" viewBox="0 0 ${svgW} ${svgH}">
      <defs><marker id="cfg-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="#58a6ffaa"/></marker></defs>
      ${edgesSvg}${nodesSvg}</svg>`;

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
        (offset) => runSlice(f.file, offset), f.local_occurrences);
    } catch (err) {
      if (current() && state.flow === f) $('flow-source-view').textContent = err.message;
    }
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
    const cols = 3, boxW = 200, boxH = 44, gapX = 40, gapY = 24;
    const svgW = Math.max(660, cols * (boxW + gapX) + 40);
    const svgH = Math.max(200, Math.ceil(ef.nodes.length / cols) * (boxH + gapY) + 40);
    const pos = new Map();
    ef.nodes.forEach((n, i) => pos.set(n.symbol_id, { x: 20 + (i % cols) * (boxW + gapX), y: 20 + Math.floor(i / cols) * (boxH + gapY), n }));
    let svg = '';
    for (const e of ef.edges) {
      if (e.from === e.to) continue;
      const a = pos.get(e.from), b = pos.get(e.to);
      if (!a || !b) continue;
      const stroke = e.kind === 'propagates' ? '#f85149' : e.kind === 'handles' ? '#3fb950' : '#d29922';
      svg += `<line x1="${a.x + boxW/2}" y1="${a.y + boxH/2}" x2="${b.x + boxW/2}" y2="${b.y + boxH/2}" stroke="${stroke}" stroke-width="1.6"/>`;
    }
    for (const { x, y, n } of pos.values()) {
      svg += `<g class="node-box" data-sym="${esc(n.symbol_id)}">
        <rect x="${x}" y="${y}" width="${boxW}" height="${boxH}" rx="6" fill="#161b22" stroke="#bc8cff" stroke-width="1.4"/>
        <text x="${x+8}" y="${y+18}" fill="#e6edf3" font-size="11" font-family="ui-monospace,monospace">${esc(n.qualified.slice(0, 24))}</text>
        <text x="${x+8}" y="${y+34}" fill="#f85149" font-size="10">${esc(n.error_type.slice(0, 28))}</text></g>`;
    }
    $('errors-svg-host').innerHTML = `<svg width="${svgW}" height="${svgH}" viewBox="0 0 ${svgW} ${svgH}">${svg}</svg>`;
    $('errors-table-wrap').innerHTML = `<table><thead><tr><th>Kind</th><th>From</th><th>To</th><th>Error Type</th><th>Line</th></tr></thead><tbody>` +
      ef.edges.map((e) => `<tr><td><span class="badge ${e.kind === 'propagates' ? 'red' : e.kind === 'handles' ? 'green' : 'amber'}">${esc(e.kind)}</span></td><td><code>${esc(e.from)}</code></td><td><code>${esc(e.to)}</code></td><td>${esc(e.error_type)}</td><td>L${e.line}</td></tr>`).join('') + `</tbody></table>`;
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
      $('coverage-summary').innerHTML = `<p><strong>${cov.covered_lines}/${cov.total_lines}</strong> lines covered (${((cov.covered_lines*100)/cov.total_lines).toFixed(1)}%)</p>`;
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
    $('dynamic-edges-wrap').innerHTML = `<p>Showing ${Math.min(40, t.dynamic_edges.length)} of ${t.dynamic_edges.length} dynamic edges</p><table><thead><tr><th>Caller</th><th>Callee</th><th>Calls</th><th>Time</th></tr></thead><tbody>` +
      t.dynamic_edges.slice(0, 40).map((e) => `<tr><td><code>${esc(e.from)}</code></td><td><code>${esc(e.to)}</code></td><td>${fmtCount(e.calls)}</td><td>${fmtNs(e.total_ns)}</td></tr>`).join('') + `</tbody></table>`;
  }

  // Functions table
  const FN_COLUMNS = [
    ['name', 'Function', false], ['package', 'Package', false], ['calls', 'Calls', true],
    ['self_ns', 'Self', true], ['inclusive_ns', 'Inclusive', true], ['max_ns', 'Longest', true],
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
    $('functions-wrap').innerHTML = `<table><thead><tr>${FN_COLUMNS.map(([k, label, num]) =>
      `<th data-sort="${k}" class="${num ? 'num' : ''}${k === key ? ' sorted' : ''}" aria-sort="${k === key ? (desc ? 'descending' : 'ascending') : 'none'}">${label}${k === key ? (desc ? ' ▾' : ' ▴') : ''}</th>`).join('')}</tr></thead><tbody>` +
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
    $('flame-status').textContent = (path.length ? `Zoomed into ${path.join(' › ')} · ` : '') + `${fmtNs(total)} · ${fmtCount(count)} nodes shown; smaller calls are merged.`;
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
  async function loadGraph() {
    epoch++;
    const current = ticket('graph');
    const flowSymbol = state.flow?.symbol_id || $('flow-symbol-input').dataset?.id || $('flow-symbol-input').value;
    state.graph = state.flow = state.diff = state.slice = state.errors = state.coverage = null;
    state.coverageError = '';
    state.sourceCache.clear();
    clear(['arch-stats', 'analysis-status', 'arch-svg-host', 'arch-detail', 'hotspots-wrap',
      'call-svg-host', 'call-limit', 'call-symbol-meta', 'call-editor-links', 'call-source-view', 'call-outline-host',
      'types-list', 'type-limit', 'types-svg-host', 'diff-stats', 'diff-changes-wrap',
      'diff-blast-wrap', 'diff-clusters', 'diff-source', 'cfg-svg-host', 'ownership-wrap',
      'flow-source-view', 'flow-locals', 'errors-svg-host', 'errors-table-wrap', 'search-modal']);
    $('rev-pill').textContent = 'Refreshing…';
    $('call-source-title').textContent = 'Source';
    $('flow-source-title').textContent = 'Source';
    $('slice-status').textContent = '';
    $('diff-status').textContent = 'Compute a diff for the current saved revision and scope.';
    renderCoverage();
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
      if (current()) $('rev-pill').textContent = `Graph unavailable: ${err.message}`;
      return;
    }
    if (state.hasCoverage) {
      try {
        const coverage = await atRevision(`/api/coverage?scope=${state.scope}`);
        if (!current()) return;
        state.coverage = coverage;
      } catch (err) {
        if (!current()) return;
        state.coverageError = err.message;
      }
      renderArch();
      renderCoverage();
    }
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
  $('coverage-toggle').addEventListener('change', renderArch);
  createSymbolPicker($('call-symbol-input'), $('call-symbol-list'), (id) => selectCallSymbol(id));
  createSymbolPicker($('flow-symbol-input'), $('flow-symbol-list'), (id) => loadFlow(id));
  ['call-depth', 'filter-direct', 'filter-trait', 'filter-extern', 'filter-glue', 'filter-indirect', 'filter-hide-tests', 'filter-core'].forEach((id) =>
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
