/**
 * Category filter & click-to-launch WebAssembly demo theater for `/showcase/`.
 */
const bar = document.querySelector<HTMLElement>('[data-showcase-filters]');
if (bar) {
  bar.hidden = false;
  const buttons = Array.from(bar.querySelectorAll<HTMLButtonElement>('[data-category]'));
  const cards = Array.from(document.querySelectorAll<HTMLElement>('[data-example-category]'));

  const filter = (cat: string) => {
    for (const btn of buttons) {
      btn.setAttribute('aria-pressed', String(btn.dataset.category === cat));
    }
    for (const card of cards) {
      card.hidden = cat !== 'all' && card.dataset.exampleCategory !== cat;
    }
  };

  for (const btn of buttons) {
    btn.addEventListener('click', () => filter(btn.dataset.category ?? 'all'));
  }
}

const theater = document.querySelector<HTMLElement>('[data-demo-theater]');
const mount = theater?.querySelector<HTMLElement>('[data-theater-mount]');
const titleEl = theater?.querySelector<HTMLElement>('[data-theater-title]');
const controlsEl = theater?.querySelector<HTMLElement>('[data-theater-controls]');
const standaloneLink = theater?.querySelector<HTMLAnchorElement>('[data-theater-standalone]');
const demoCards = Array.from(document.querySelectorAll<HTMLElement>('[data-demo-card]'));

if (theater && mount) {
  const stopDemo = () => {
    mount.innerHTML = '';
    theater.hidden = true;
    for (const card of demoCards) card.removeAttribute('data-active');
  };

  document.querySelectorAll<HTMLButtonElement>('[data-launch-demo]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const id = btn.dataset.launchDemo ?? '';
      const src = btn.dataset.demoSrc ?? '';
      const title = btn.dataset.demoTitle ?? 'Live Demo';
      const controls = btn.dataset.demoControls ?? '';
      if (!src) return;

      for (const card of demoCards) {
        if (card.dataset.demoCard === id) card.dataset.active = 'true';
        else card.removeAttribute('data-active');
      }

      if (titleEl) titleEl.textContent = title;
      if (controlsEl) controlsEl.textContent = controls;
      if (standaloneLink) standaloneLink.href = src;

      const iframe = document.createElement('iframe');
      iframe.src = src;
      iframe.title = `${title} — Ebe WebAssembly demo`;
      iframe.allow = 'fullscreen';
      mount.innerHTML = '';
      mount.appendChild(iframe);
      theater.hidden = false;
      theater.scrollIntoView({ behavior: 'smooth', block: 'center' });
    });
  });

  theater.querySelector('[data-theater-stop]')?.addEventListener('click', stopDemo);
  theater.querySelector('[data-theater-fullscreen]')?.addEventListener('click', () => {
    const iframe = mount.querySelector('iframe');
    iframe?.requestFullscreen?.().catch(() => {});
  });
}
