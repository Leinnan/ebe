/**
 * "Copy page as Markdown": the page's markdown twin, fetched from this site, to the clipboard.
 */
const loaded = new Map<string, Promise<string>>();

function load(url: string): Promise<string> {
  let text = loaded.get(url);
  if (!text) {
    text = fetch(url).then((response) => {
      if (!response.ok) throw new Error(`${response.status} for ${url}`);
      return response.text();
    });
    text.catch(() => loaded.delete(url));
    loaded.set(url, text);
  }
  return text;
}

async function copy(url: string): Promise<void> {
  // Writing a ClipboardItem whose content is still being fetched keeps the click's
  // permission to write in Safari; elsewhere, or when that fails, write the text itself.
  if (typeof ClipboardItem !== 'undefined' && navigator.clipboard?.write) {
    try {
      const blob = load(url).then((text) => new Blob([text], { type: 'text/plain' }));
      await navigator.clipboard.write([new ClipboardItem({ 'text/plain': blob })]);
      return;
    } catch {
      // Fall through.
    }
  }
  await navigator.clipboard.writeText(await load(url));
}

document.querySelectorAll<HTMLButtonElement>('[data-copy-markdown]').forEach((button) => {
  const url = button.dataset.copyMarkdown;
  const label = button.querySelector<HTMLElement>('[data-copy-markdown-label]');
  if (!url || !label) return;
  const idle = label.textContent ?? '';
  const prefetch = () => void load(url).catch(() => {});
  button.addEventListener('pointerenter', prefetch, { once: true });
  button.addEventListener('focus', prefetch, { once: true });
  button.addEventListener('click', async () => {
    try {
      await copy(url);
      label.textContent = 'Copied ✓';
    } catch {
      label.textContent = 'Copy failed';
    }
    setTimeout(() => {
      label.textContent = idle;
    }, 1600);
  });
});
