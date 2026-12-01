/**
 * What the API pages do once loaded: the sidebar's package filter, the "Hide C bindings"
 * switch (remembered), and opening the folded bindings block a link points into.
 */

const HIDE_KEY = 'ebe-hide-bindings';
const root = document.documentElement;

function setHidden(hidden: boolean) {
  root.toggleAttribute('data-hide-bindings', hidden);
  document.querySelectorAll<HTMLInputElement>('[data-bindings-toggle]').forEach((box) => {
    box.checked = hidden;
  });
}

let initiallyHidden = false;
try {
  initiallyHidden = localStorage.getItem(HIDE_KEY) === '1';
} catch {
  // Storage blocked: show everything.
}
setHidden(initiallyHidden);
document.querySelectorAll<HTMLInputElement>('[data-bindings-toggle]').forEach((box) => bindToggle(box));


function bindToggle(box: HTMLInputElement) {
  box.checked = root.hasAttribute('data-hide-bindings');
  box.closest<HTMLElement>('[hidden]')?.removeAttribute('hidden');
  box.addEventListener('change', () => {
    setHidden(box.checked);
    try {
      localStorage.setItem(HIDE_KEY, box.checked ? '1' : '0');
    } catch {
      // Not remembered.
    }
  });
}

// The package filter of the sidebar: keeps the packages whose name has the text in it.
function bindFilter(input: HTMLInputElement) {
  input.hidden = false;
  const nav = input.closest<HTMLElement>('[data-api-nav]');
  if (!nav) return;
  const rows = Array.from(nav.querySelectorAll<HTMLElement>('[data-filter-text]'));
  const groups = Array.from(nav.querySelectorAll<HTMLElement>('[data-api-nav-group]'));
  input.addEventListener('input', () => {
    const query = input.value.trim().toLowerCase();
    for (const row of rows) row.hidden = query !== '' && !(row.dataset.filterText ?? '').includes(query);
    for (const group of groups) {
      group.hidden = query !== '' && !group.querySelector('[data-filter-text]:not([hidden])');
    }
  });
}

document.querySelectorAll<HTMLInputElement>('[data-api-nav-filter]').forEach(bindFilter);

// The small-screen menu gets a copy of the sidebar when first opened, rather than a second
// copy in every page.
const mobile = document.querySelector<HTMLElement>('[data-api-mobile-nav]');
const sidebarNav = document.querySelector<HTMLElement>('.docs-sidebar [data-api-nav]');
mobile?.closest('details')?.addEventListener(
  'toggle',
  () => {
    if (!sidebarNav || mobile.querySelector('[data-api-nav]')) return;
    const copy = sidebarNav.cloneNode(true) as HTMLElement;
    mobile.replaceChildren(copy);
    copy.querySelectorAll<HTMLInputElement>('[data-api-nav-filter]').forEach(bindFilter);
    copy.querySelectorAll<HTMLInputElement>('[data-bindings-toggle]').forEach(bindToggle);
  },
  { once: true },
);

// A link to a binding (`#fn.SDL_Init`) lands in a folded block: unfold it, then go there.
function revealTarget() {
  let id = '';
  try {
    id = decodeURIComponent(window.location.hash.slice(1));
  } catch {
    return;
  }
  const target = id ? document.getElementById(id) : null;
  const folded = target?.closest('details');
  if (target && folded && !folded.open) {
    folded.open = true;
    target.scrollIntoView();
  }
  if (target && root.hasAttribute('data-hide-bindings') && target.closest('[data-bindings]')) {
    setHidden(false);
    target.scrollIntoView();
  }
}
revealTarget();
window.addEventListener('hashchange', revealTarget);
