/**
 * Shared progressive-enhancement controller for `[data-tabs]` widgets and `[data-copy]`
 * buttons across the landing page, `/why-ebe/`, `/benchmarks/`, `/showcase/`, and `/install/`.
 */
const ua = navigator.userAgent;
const isWindows = /Windows/i.test(ua);
const isLinux = /Linux/i.test(ua) && !/Android/i.test(ua);

document.querySelectorAll<HTMLElement>('[data-tabs]').forEach((widget) => {
  const tablist = widget.querySelector<HTMLElement>('[role="tablist"]');
  if (!tablist) return;

  const tabs = Array.from(tablist.querySelectorAll<HTMLButtonElement>('[role="tab"]'));
  if (!tabs.length) return;

  function select(selected: HTMLButtonElement) {
    for (const tab of tabs) {
      const active = tab === selected;
      tab.setAttribute('aria-selected', String(active));
      tab.tabIndex = active ? 0 : -1;
      const panelId = tab.getAttribute('aria-controls');
      const panel = panelId ? document.getElementById(panelId) : null;
      if (panel) panel.hidden = !active;
    }
  }

  const windowsTab = tabs.find((tab) => tab.hasAttribute('data-default-on-windows'));
  const linuxTab = tabs.find((tab) => tab.hasAttribute('data-default-on-linux'));
  const initialTab = (isWindows && windowsTab) || (isLinux && linuxTab) || tabs[0];

  for (const tab of tabs) {
    tab.addEventListener('click', () => select(tab));
  }

  tablist.addEventListener('keydown', (event) => {
    const index = tabs.findIndex((tab) => tab === event.target);
    if (index < 0) return;

    const destinations: Record<string, number> = {
      ArrowRight: (index + 1) % tabs.length,
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    };
    const nextIndex = destinations[event.key];
    if (typeof nextIndex !== 'number') return;
    event.preventDefault();
    const nextTab = tabs[nextIndex];
    select(nextTab);
    nextTab.focus();
  });

  select(initialTab);
  widget.dataset.enhanced = '';
});

document.querySelectorAll<HTMLButtonElement>('button[data-copy]').forEach((button) => {
  const feedback = button.parentElement?.querySelector<HTMLElement>('[data-copy-feedback]');
  const defaultLabel = button.textContent ?? 'Copy';
  let feedbackTimeout: ReturnType<typeof setTimeout>;

  button.addEventListener('click', async () => {
    const text = button.dataset.copy;
    if (!text) return;
    let ok = true;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      ok = false;
    }

    clearTimeout(feedbackTimeout);
    if (feedback) {
      feedback.textContent = ok ? 'Copied' : 'Copy failed';
    } else {
      button.textContent = ok ? 'Copied ✓' : 'Failed';
    }
    feedbackTimeout = setTimeout(() => {
      if (feedback) feedback.textContent = '';
      else button.textContent = defaultLabel;
    }, 2200);
  });
});

document.documentElement.dataset.interactiveReady = '';
