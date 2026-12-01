/**
 * The parts of API pages that are rendered as strings rather than components, because there
 * are thousands of them on one page: the rows of C bindings.
 */
import {
  TYPE_KINDS,
  anchorOf,
  apiUrl,
  escapeHtml,
  kindWord,
  signatureText,
  type ApiFile,
  type ApiItem,
} from './api';

/** The first sentence of a summary, at most about 160 characters. */
export function firstSentence(summary: string | undefined): string {
  if (!summary) return '';
  const end = /[.!?](?=\s|$)/.exec(summary);
  const sentence = end ? summary.slice(0, end.index + 1) : summary;
  return sentence.length > 170 ? `${sentence.slice(0, 160).trimEnd()}…` : sentence;
}

/** What a generated file holds, in words: `1228 functions, 164 structs`. */
export function fileContents(items: ApiItem[]): string {
  const counts = new Map<string, number>();
  for (const item of items) counts.set(item.kind, (counts.get(item.kind) ?? 0) + 1);
  return [...counts.entries()]
    .sort((a, b) => b[1] - a[1])
    .map(([kind, n]) => `${n} ${kindWord(kind)}${n === 1 ? '' : 's'}`)
    .join(', ');
}

/**
 * A declaration on one line without what the row shows already: `pub` and the name.
 * `pub fn SDL_Init(flags: u32) -> bool` is `fn(flags: u32) -> bool`; `pub const X: i32 = 0`
 * is `const: i32 = 0`.
 */
export function compactDeclaration(item: ApiItem): string {
  const text = signatureText(item.signature);
  const name = item.name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const lead = new RegExp(`^(?:#\\[[^\\]]*\\]\\s*)*pub\\s+((?:unchecked\\s+)?(?:fn|const|static))\\s+${name}\\b\\s*`).exec(text);
  return lead ? lead[1] + text.slice(lead[0].length) : text;
}

/**
 * One line per item of a generated file: name (an anchor, or a link to a type's page), the
 * declaration on one line, the first sentence of its doc.
 */
export function compactRowsHtml(items: ApiItem[]): string {
  let out = '';
  for (const item of items) {
    const typeLike = TYPE_KINDS.has(item.kind);
    const name = escapeHtml(item.name);
    if (typeLike) {
      out += `<li><a href="${escapeHtml(apiUrl(item.id))}">${name}</a><code>${kindWord(item.kind)}</code>`;
    } else {
      const anchor = escapeHtml(anchorOf(item.id));
      out += `<li id="${anchor}"><a href="#${anchor}">${name}</a><code>${escapeHtml(compactDeclaration(item))}</code>`;
    }
    const sentence = firstSentence(item.summary);
    out += sentence ? `<span>${escapeHtml(sentence)}</span></li>` : '</li>';
  }
  return out;
}

/** The logical file's name without its package directory: `ffi.ebe`. */
export function fileName(file: ApiFile): string {
  return file.path.slice(file.path.lastIndexOf('/') + 1);
}

/** An anchor for a file's section: `file-ffi`. */
export function fileAnchor(file: ApiFile): string {
  return `file-${fileName(file).replace(/\.ebe$/, '').replace(/[^A-Za-z0-9_-]/g, '-')}`;
}
