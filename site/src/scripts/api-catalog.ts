/**
 * The catalog's filters: category chips (one at a time, again to clear) and a text box,
 * over the package cards. Without this script the chips are links to the categories.
 */
const input = document.querySelector<HTMLInputElement>('[data-catalog-filter]');
const chips = Array.from(document.querySelectorAll<HTMLAnchorElement>('[data-chip]'));
const cards = Array.from(document.querySelectorAll<HTMLElement>('[data-package]'));
const categories = Array.from(document.querySelectorAll<HTMLElement>('[data-catalog-category]'));
const groups = Array.from(document.querySelectorAll<HTMLElement>('[data-catalog-group]'));
const empty = document.querySelector<HTMLElement>('[data-catalog-empty]');
let chosen = '';

function apply() {
  const query = (input?.value ?? '').trim().toLowerCase();
  let shown = 0;
  for (const card of cards) {
    const visible =
      (!chosen || card.dataset.category === chosen) &&
      (!query || (card.dataset.filterText ?? '').includes(query));
    card.hidden = !visible;
    if (visible) shown += 1;
  }
  for (const block of [...categories, ...groups]) {
    block.hidden = !block.querySelector('[data-package]:not([hidden])');
  }
  if (empty) empty.hidden = shown > 0;
  for (const chip of chips) chip.setAttribute('aria-pressed', String(chip.dataset.chip === chosen));
}

if (input) {
  input.hidden = false;
  input.addEventListener('input', apply);
}
for (const chip of chips) {
  chip.setAttribute('role', 'button');
  chip.setAttribute('aria-pressed', 'false');
  chip.addEventListener('click', (event) => {
    event.preventDefault();
    chosen = chosen === chip.dataset.chip ? '' : (chip.dataset.chip ?? '');
    apply();
  });
}
