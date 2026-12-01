/**
 * What the guide and API pages do once loaded: copy buttons on code blocks, keyboard
 * scrolling for wide tables, and the "On this page" list following the reader.
 */

for (const root of document.querySelectorAll<HTMLElement>('[data-prose-root]')) {
  root.querySelectorAll('pre').forEach((pre) => {
    const code = pre.querySelector('code');
    if (!code || pre.closest('.code-block')) return;
    pre.tabIndex = 0;
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'code-copy-btn';
    btn.textContent = 'Copy';
    btn.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(code.textContent || '');
        btn.textContent = 'Copied ✓';
        setTimeout(() => {
          btn.textContent = 'Copy';
        }, 1500);
      } catch {
        // Clipboard blocked.
      }
    });
    const block = document.createElement('div');
    block.className = 'code-block';
    pre.before(block);
    block.append(btn, pre);
  });

  root.querySelectorAll('table').forEach((table) => {
    table.tabIndex = 0;
  });
}

const tocLinks = Array.from(document.querySelectorAll<HTMLAnchorElement>('[data-toc-link]'));
if (tocLinks.length > 0 && 'IntersectionObserver' in window) {
  const targets = tocLinks
    .map((link) => document.getElementById(link.dataset.tocLink ?? ''))
    .filter((el): el is HTMLElement => el !== null);
  if (targets.length > 0) {
    const setActive = (id: string) => {
      tocLinks.forEach((a) => a.classList.toggle('is-active', a.dataset.tocLink === id));
    };
    setActive(targets[0].id);
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            setActive(entry.target.id);
            break;
          }
        }
      },
      { rootMargin: '-80px 0px -70% 0px', threshold: 0 },
    );
    targets.forEach((target) => observer.observe(target));
  }
}
