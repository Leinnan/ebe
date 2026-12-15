/**
 * Interactive browser playground powered by `public/play-wasm/ebe_play.js` + `ebe_play_bg.wasm`.
 * Runs real syntax parsing, type checking, MIR move checking, hover type inspection, and `ebe fmt`.
 */
interface Preset {
  id: string;
  label: string;
  summary: string;
  code: string;
}

interface JsNote {
  line: number;
  col: number;
  message: string;
}

interface JsDiagnostic {
  severity: 'error' | 'warning';
  stage: string;
  code: string | null;
  message: string;
  start: number;
  end: number;
  line: number;
  col: number;
  end_line: number;
  end_col: number;
  notes: JsNote[];
}

interface JsTypeSpan {
  start: number;
  end: number;
  ty: string;
}

interface JsSymbol {
  name: string;
  kind: string;
  detail: string;
  line: number;
}

interface CheckResult {
  diagnostics: JsDiagnostic[];
  types: JsTypeSpan[];
  symbols: JsSymbol[];
  core_packages: number;
}

interface FormatResult {
  ok: boolean;
  formatted: string | null;
  error: string | null;
}

interface WasmModule {
  default(init?: { module_or_path: string }): Promise<unknown>;
  init_core(): string;
  check_source(source: string): string;
  format_source(source: string): string;
}

const shell = document.getElementById('ebe-playground');
const editor = document.getElementById('ebe-play-editor') as HTMLTextAreaElement | null;

if (shell && editor) {
  const presets: Preset[] = JSON.parse(shell.dataset.presets ?? '[]');
  const gutter = shell.querySelector<HTMLElement>('[data-gutter]')!;
  const cursorPosEl = shell.querySelector<HTMLElement>('[data-cursor-pos]')!;
  const cursorTypeEl = shell.querySelector<HTMLElement>('[data-cursor-type]')!;
  const statusEl = shell.querySelector<HTMLElement>('[data-play-status]')!;
  const diagCountEl = shell.querySelector<HTMLElement>('[data-diag-count]')!;
  const symCountEl = shell.querySelector<HTMLElement>('[data-sym-count]')!;
  const diagsPanel = shell.querySelector<HTMLElement>('[data-panel-diags]')!;
  const symbolsPanel = shell.querySelector<HTMLElement>('[data-panel-symbols]')!;
  const presetSummaryEl = shell.querySelector<HTMLElement>('[data-preset-summary]')!;
  const toastEl = shell.querySelector<HTMLElement>('[data-play-toast]')!;
  const presetBtns = Array.from(shell.querySelectorAll<HTMLButtonElement>('[data-preset]'));
  const outputTabs = Array.from(shell.querySelectorAll<HTMLButtonElement>('[data-output-tab]'));

  let activePreset = presets[0];
  let wasm: WasmModule | null = null;
  let lastTypes: JsTypeSpan[] = [];
  let lastDiags: JsDiagnostic[] = [];
  let toastTimer: ReturnType<typeof setTimeout>;

  const escapeHtml = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

  const showToast = (msg: string) => {
    clearTimeout(toastTimer);
    toastEl.textContent = msg;
    toastTimer = setTimeout(() => {
      toastEl.textContent = '';
    }, 2400);
  };

  // UTF-8 byte offset from UTF-16 JS cursor offset (matching Rust byte spans).
  const encoder = new TextEncoder();
  const byteOffsetOf = (text: string, utf16Index: number) =>
    encoder.encode(text.slice(0, utf16Index)).length;

  const utf16OffsetOf = (text: string, targetByte: number) => {
    let bytes = 0;
    for (let i = 0; i < text.length; i++) {
      if (bytes >= targetByte) return i;
      const cp = text.codePointAt(i) ?? 0;
      bytes += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
      if (cp >= 0x10000) i++;
    }
    return text.length;
  };

  const renderGutter = () => {
    const lineCount = editor.value.split('\n').length;
    const severities = new Map<number, 'error' | 'warning'>();
    for (const d of lastDiags) {
      const prev = severities.get(d.line);
      if (d.severity === 'error' || prev !== 'error') severities.set(d.line, d.severity);
    }
    let html = '';
    for (let i = 1; i <= lineCount; i++) {
      const sev = severities.get(i);
      const cls = sev === 'error' ? 'gutter-line gutter-err' : sev === 'warning' ? 'gutter-line gutter-warn' : 'gutter-line';
      html += `<span class="${cls}">${i}</span>`;
    }
    gutter.innerHTML = html;
  };

  const updateCursorInfo = () => {
    const idx = editor.selectionStart ?? 0;
    const before = editor.value.slice(0, idx);
    const line = before.split('\n').length;
    const col = idx - before.lastIndexOf('\n');
    cursorPosEl.textContent = `Ln ${line}, Col ${col}`;

    if (!lastTypes.length) return;
    const b = byteOffsetOf(editor.value, idx);
    const hit = lastTypes.find((t) => b >= t.start && b <= t.end);
    cursorTypeEl.textContent = hit ? hit.ty : 'Move the cursor over an expression…';
  };

  const renderDiagnostics = (res: CheckResult, elapsedMs: number) => {
    lastDiags = res.diagnostics;
    lastTypes = res.types;
    renderGutter();
    updateCursorInfo();

    const errors = res.diagnostics.filter((d) => d.severity === 'error').length;
    const warnings = res.diagnostics.filter((d) => d.severity === 'warning').length;
    diagCountEl.textContent = String(res.diagnostics.length);
    symCountEl.textContent = String(res.symbols.length);

    if (errors === 0) {
      statusEl.dataset.state = 'ok';
      statusEl.textContent = `✓ OK${warnings ? ` (${warnings} warn)` : ''} · ${elapsedMs.toFixed(1)} ms`;
    } else {
      statusEl.dataset.state = 'err';
      statusEl.textContent = `${errors} error${errors === 1 ? '' : 's'}${warnings ? `, ${warnings} warn` : ''} · ${elapsedMs.toFixed(1)} ms`;
    }

    if (res.diagnostics.length === 0) {
      diagsPanel.innerHTML = `<div class="diag-ok">✓ No syntax, type, or move-checking errors (${res.core_packages} core packages active).</div>`;
    } else {
      diagsPanel.innerHTML = res.diagnostics
        .map((d, i) => {
          const notesHtml = d.notes.length
            ? `<ul class="diag-notes">${d.notes
                .map((n) => `<li><strong>line ${n.line}:${n.col}</strong>: ${escapeHtml(n.message)}</li>`)
                .join('')}</ul>`
            : '';
          return `<button type="button" class="diag-card diag-card-${d.severity}" data-diag-index="${i}">
            <div class="diag-head">
              <span class="diag-sev-${d.severity}">${d.severity}</span>
              <span class="diag-stage">[${escapeHtml(d.stage)}${d.code ? ` · ${escapeHtml(d.code)}` : ''}]</span>
              <span class="diag-loc">line ${d.line}:${d.col}</span>
            </div>
            <p class="diag-msg">${escapeHtml(d.message)}</p>
            ${notesHtml}
          </button>`;
        })
        .join('');
    }

    if (res.symbols.length === 0) {
      symbolsPanel.innerHTML = `<p class="output-placeholder">No top-level declarations found.</p>`;
    } else {
      symbolsPanel.innerHTML = res.symbols
        .map(
          (s) => `<div class="sym-row">
            <span class="sym-kind">${escapeHtml(s.kind)}</span>
            <span class="sym-detail">${escapeHtml(s.detail)}</span>
            <span class="sym-line">L${s.line}</span>
          </div>`,
        )
        .join('');
    }
  };

  let checkTimer: ReturnType<typeof setTimeout>;
  const runCheck = () => {
    if (!wasm) return;
    const t0 = performance.now();
    const raw = wasm.check_source(editor.value);
    const elapsed = performance.now() - t0;
    const res = JSON.parse(raw) as CheckResult;
    renderDiagnostics(res, elapsed);
  };

  const scheduleCheck = () => {
    renderGutter();
    clearTimeout(checkTimer);
    checkTimer = setTimeout(runCheck, 90);
  };

  // Decode shared `#code=<base64url>` if present.
  const loadFromHash = () => {
    const hash = window.location.hash;
    if (!hash.startsWith('#code=')) return false;
    try {
      const b64 = hash.slice(6).replace(/-/g, '+').replace(/_/g, '/');
      const bin = atob(b64);
      const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
      editor.value = new TextDecoder().decode(bytes);
      presetSummaryEl.textContent = 'Loaded the code from the link.';
      for (const b of presetBtns) b.setAttribute('aria-pressed', 'false');
      return true;
    } catch {
      return false;
    }
  };

  const selectPreset = (preset: Preset) => {
    activePreset = preset;
    editor.value = preset.code;
    presetSummaryEl.textContent = preset.summary;
    for (const b of presetBtns) {
      b.setAttribute('aria-pressed', String(b.dataset.preset === preset.id));
    }
    if (window.location.hash.startsWith('#code=')) {
      history.replaceState(null, '', window.location.pathname);
    }
    runCheck();
  };

  for (const btn of presetBtns) {
    btn.addEventListener('click', () => {
      const found = presets.find((p) => p.id === btn.dataset.preset);
      if (found) selectPreset(found);
    });
  }

  for (const tab of outputTabs) {
    tab.addEventListener('click', () => {
      const target = tab.dataset.outputTab;
      for (const t of outputTabs) t.setAttribute('aria-selected', String(t === tab));
      diagsPanel.hidden = target !== 'diags';
      symbolsPanel.hidden = target !== 'symbols';
    });
  }

  diagsPanel.addEventListener('click', (e) => {
    const btn = (e.target as Element).closest<HTMLButtonElement>('[data-diag-index]');
    if (!btn) return;
    const d = lastDiags[Number(btn.dataset.diagIndex)];
    if (!d) return;
    const start = utf16OffsetOf(editor.value, d.start);
    const end = Math.max(start, utf16OffsetOf(editor.value, d.end));
    editor.focus();
    editor.setSelectionRange(start, end);
    updateCursorInfo();
  });

  const doFormat = () => {
    if (!wasm) return;
    const res = JSON.parse(wasm.format_source(editor.value)) as FormatResult;
    if (res.ok && res.formatted !== null) {
      editor.value = res.formatted;
      runCheck();
      showToast('Formatted with ebe fmt');
    } else {
      showToast(res.error ?? 'Format failed');
    }
  };

  shell.querySelector('[data-action="format"]')?.addEventListener('click', doFormat);
  shell.querySelector('[data-action="reset"]')?.addEventListener('click', () => {
    if (activePreset) {
      selectPreset(activePreset);
      showToast('Example restored');
    }
  });
  shell.querySelector('[data-action="copy"]')?.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(editor.value);
      showToast('Code copied');
    } catch {
      showToast('Copy failed');
    }
  });
  shell.querySelector('[data-action="share"]')?.addEventListener('click', async () => {
    const bytes = encoder.encode(editor.value);
    let bin = '';
    for (const b of bytes) bin += String.fromCharCode(b);
    const b64 = btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    const url = `${window.location.origin}${window.location.pathname}#code=${b64}`;
    history.replaceState(null, '', `#code=${b64}`);
    try {
      await navigator.clipboard.writeText(url);
      showToast('Link copied');
    } catch {
      showToast('Link updated in the address bar');
    }
  });

  editor.addEventListener('input', scheduleCheck);
  editor.addEventListener('scroll', () => {
    gutter.scrollTop = editor.scrollTop;
  });
  editor.addEventListener('click', updateCursorInfo);
  editor.addEventListener('keyup', updateCursorInfo);
  editor.addEventListener('keydown', (e) => {
    if (e.key === 'Tab') {
      e.preventDefault();
      const s = editor.selectionStart;
      const end = editor.selectionEnd;
      editor.value = `${editor.value.slice(0, s)}    ${editor.value.slice(end)}`;
      editor.selectionStart = editor.selectionEnd = s + 4;
      scheduleCheck();
    } else if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault();
      runCheck();
    } else if (e.shiftKey && e.altKey && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      doFormat();
    }
  });

  loadFromHash();
  renderGutter();

  // Load and initialize the WebAssembly compiler frontend.
  (async () => {
    try {
      const t0 = performance.now();
      const mod = (await import(/* @vite-ignore */ shell.dataset.wasmJs ?? '')) as WasmModule;
      await mod.default({ module_or_path: shell.dataset.wasmBin ?? '' });
      mod.init_core();
      const initMs = performance.now() - t0;
      wasm = mod;
      showToast(`Compiler ready in ${Math.round(initMs)} ms`);
      runCheck();
    } catch (err) {
      statusEl.dataset.state = 'err';
      statusEl.textContent = 'The compiler did not load';
      diagsPanel.innerHTML = `<p class="output-placeholder">Could not initialize WebAssembly compiler: ${escapeHtml(String(err))}</p>`;
    }
  })();
}
