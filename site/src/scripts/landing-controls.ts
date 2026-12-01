const landing = document.querySelector<HTMLElement>('.landing');

landing?.querySelectorAll<HTMLElement>('[data-tabs]').forEach((widget) => {
  const tablist = widget.querySelector<HTMLElement>('[role="tablist"]');
  if (!tablist) return;

  const tabs = Array.from(tablist.querySelectorAll<HTMLButtonElement>('[role="tab"]'));

  function select(selected: HTMLButtonElement) {
    for (const tab of tabs) {
      const active = tab === selected;
      tab.setAttribute('aria-selected', String(active));
      tab.tabIndex = active ? 0 : -1;
      const panel = document.getElementById(tab.getAttribute('aria-controls') ?? '');
      if (panel) panel.hidden = !active;
    }
  }

  const linuxTab = tabs.find((tab) => tab.hasAttribute('data-default-on-linux'));
  const usesLinux = /Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent);
  const initialTab = (usesLinux && linuxTab) || tabs[0];
  if (!initialTab) return;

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

landing?.querySelectorAll<HTMLButtonElement>('button[data-copy]').forEach((button) => {
  const feedback = button.parentElement?.querySelector<HTMLElement>('[data-copy-feedback]');
  let feedbackTimeout: ReturnType<typeof setTimeout>;

  button.addEventListener('click', async () => {
    const text = button.dataset.copy;
    if (!text || !feedback) return;
    let message = 'Copied';
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      message = 'Copy failed. Select the text to copy it.';
    }

    clearTimeout(feedbackTimeout);
    feedback.textContent = message;
    feedbackTimeout = setTimeout(() => {
      feedback.textContent = '';
    }, 3000);
  });
});

if (landing) landing.dataset.enhanced = '';
