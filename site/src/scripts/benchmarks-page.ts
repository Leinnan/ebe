/**
 * Scale filter controls for `/benchmarks/` (progressive enhancement: all rows show with zero JS).
 */
const group = document.querySelector<HTMLElement>('[data-scale-filters]');
if (group) {
  group.hidden = false;
  const buttons = Array.from(group.querySelectorAll<HTMLButtonElement>('[data-scale]'));
  const rows = Array.from(document.querySelectorAll<HTMLElement>('[data-scale-group]'));

  const applyScale = (scale: string) => {
    for (const btn of buttons) {
      btn.setAttribute('aria-pressed', String(btn.dataset.scale === scale));
    }
    for (const row of rows) {
      const kind = row.dataset.scaleGroup;
      const show =
        scale === 'all' ||
        (scale === 'hand' && kind === 'hand') ||
        (scale === 'large' && kind === 'large');
      row.hidden = !show;
    }
  };

  for (const btn of buttons) {
    btn.addEventListener('click', () => applyScale(btn.dataset.scale ?? 'all'));
  }
}
