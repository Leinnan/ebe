// The page of "Ebe: Show Memory Layout": the bytes of a type drawn to scale, from the
// answer of the language server's `ebe/typeLayout` request. That answer is what
// `ebe inspect layout --format json` prints for one type, with the same names.

export interface FieldLayout {
  name: string;
  ty: string;
  offset: number;
  size: number;
  align: number;
  padding_after?: number;
}

export interface VariantLayout {
  name: string;
  size: number;
  fields?: FieldLayout[];
}

export interface TypeLayout {
  name: string;
  path?: string;
  kind: "struct" | "enum" | "array" | "primitive" | "pointer";
  file?: string;
  line?: number;
  status: { state: "known" } | { state: "depends_on"; params: string[] } | { state: "unknown"; reason: string };
  size: number;
  align: number;
  pointer_bytes: number;
  fields?: FieldLayout[];
  tag?: { offset: number; size: number; padding_after?: number };
  variants?: VariantLayout[];
  element?: { ty: string; count: number; size: number };
  padding?: { total: number; avoidable: number };
  best_order?: { fields: string[]; size: number };
  order_fixed?: "keep_order" | "reflect" | "extern" | "simd";
  other_pointer?: { pointer_bytes: number; size: number; align: number };
}

const CACHE_LINE = 64;

const ORDER_FIXED: Record<string, string> = {
  keep_order: "it is marked `#[keep_order]`",
  reflect: "a `#[reflect]` type shows its fields in their order",
  extern: "C code declares the same fields in the same order",
  simd: "a `#[simd]` type is four lanes in a row",
};

function escape(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function percent(part: number, whole: number): string {
  return whole > 0 ? `${((part * 100) / whole).toFixed(3)}%` : "0%";
}

interface Cell {
  offset: number;
  size: number;
  label: string;
  detail: string;
  kind: "field" | "hole" | "tag" | "unused";
}

/** The fields as cells, with a cell for each hole after one. */
function cells(fields: FieldLayout[]): Cell[] {
  const out: Cell[] = [];
  for (const field of fields) {
    out.push({
      offset: field.offset,
      size: field.size,
      label: field.name,
      detail: `${field.name}: ${field.ty}, offset ${field.offset}, size ${field.size}, align ${field.align}`,
      kind: "field",
    });
    const hole = field.padding_after ?? 0;
    if (hole > 0) {
      const at = field.offset + field.size;
      out.push({ offset: at, size: hole, label: `${hole}`, detail: `${hole} bytes of padding at offset ${at}`, kind: "hole" });
    }
  }
  return out;
}

/** One bar `total` bytes wide, with a mark where each cache line starts. */
function bar(row: Cell[], total: number, caption: string): string {
  const parts = row
    .filter((cell) => cell.size > 0)
    .map(
      (cell) =>
        `<div class="cell ${cell.kind}" style="left:${percent(cell.offset, total)};width:${percent(cell.size, total)}" title="${escape(cell.detail)}"><span>${escape(cell.label)}</span></div>`,
    );
  const marks: string[] = [];
  for (let at = CACHE_LINE; at < total; at += CACHE_LINE) {
    marks.push(`<div class="line" style="left:${percent(at, total)}" title="a cache line starts at byte ${at}"></div>`);
  }
  return `<div class="row"><div class="caption">${escape(caption)}</div><div class="bar">${parts.join("")}${marks.join("")}</div></div>`;
}

/** The fields in another order, placed as the compiler would place them. */
function placed(fields: FieldLayout[], order: string[], align: number): FieldLayout[] {
  const out: FieldLayout[] = [];
  let at = 0;
  for (const name of order) {
    const field = fields.find((f) => f.name === name);
    if (!field) {
      continue;
    }
    const step = Math.max(field.align, 1);
    at = Math.ceil(at / step) * step;
    out.push({ ...field, offset: at, padding_after: 0 });
    at += field.size;
  }
  const last = out[out.length - 1];
  if (last) {
    const whole = Math.max(align, 1);
    last.padding_after = Math.ceil(at / whole) * whole - at;
  }
  return out;
}

function table(rows: Cell[]): string {
  const body = rows
    .map((cell) => {
      const what = cell.kind === "hole" ? "(padding)" : cell.kind === "tag" ? "(tag)" : escape(cell.detail.split(",")[0]);
      return `<tr class="${cell.kind}"><td>${cell.offset}</td><td>${cell.size}</td><td>${what}</td></tr>`;
    })
    .join("");
  return `<table><thead><tr><th>offset</th><th>size</th><th>field</th></tr></thead><tbody>${body}</tbody></table>`;
}

function summary(layout: TypeLayout): string {
  if (layout.status.state === "depends_on") {
    return `layout depends on ${layout.status.params.join(", ")}`;
  }
  if (layout.status.state === "unknown") {
    return `no layout: ${layout.status.reason}`;
  }
  const padding = layout.padding?.total ?? 0;
  const share = layout.size > 0 ? Math.round((padding * 100) / layout.size) : 0;
  return `size ${layout.size}, align ${layout.align}` + (padding > 0 ? `, padding ${padding} (${share}%)` : "");
}

/** The whole page for a type. It runs no script and loads nothing. */
export function layoutHtml(layout: TypeLayout): string {
  const known = layout.status.state === "known";
  const fields = layout.fields ?? [];
  const variants = layout.variants ?? [];
  const sections: string[] = [];
  const keyword = layout.kind === "struct" || layout.kind === "enum" ? `${layout.kind} ` : "";
  const where = layout.file && layout.line ? ` <span class="where">${escape(layout.file)}:${layout.line}</span>` : "";
  sections.push(`<h1>${keyword}${escape(layout.name)}${where}</h1>`);
  sections.push(`<p class="summary">${escape(summary(layout))}</p>`);

  if (known && layout.kind === "struct" && fields.length > 0) {
    const now = cells(fields);
    sections.push(bar(now, layout.size, "as declared"));
    const best = layout.best_order;
    if (best && !layout.order_fixed) {
      sections.push(bar(cells(placed(fields, best.fields, layout.align)), layout.size, `reordered: ${best.size} bytes`));
      sections.push(`<p>Reorder to ${best.size} bytes: <code>${escape(best.fields.join(", "))}</code></p>`);
    } else if (best && layout.order_fixed) {
      sections.push(
        `<p>Another field order would take ${best.size} bytes, but the order is fixed: ${escape(ORDER_FIXED[layout.order_fixed] ?? layout.order_fixed)}.</p>`,
      );
    }
    sections.push(table(now));
  } else if (known && layout.kind === "enum") {
    const tag = layout.tag;
    const tagCell: Cell[] = tag
      ? [{ offset: tag.offset, size: tag.size, label: "tag", detail: `the tag, offset ${tag.offset}, size ${tag.size}`, kind: "tag" }]
      : [];
    let largest: VariantLayout | undefined;
    for (const variant of variants) {
      if (!largest || variant.size > largest.size) {
        largest = variant;
      }
      const row = [...tagCell, ...cells(variant.fields ?? [])];
      if (variant.size < layout.size) {
        row.push({
          offset: variant.size,
          size: layout.size - variant.size,
          label: "",
          detail: `${layout.size - variant.size} bytes this variant does not use`,
          kind: "unused",
        });
      }
      sections.push(bar(row, layout.size, `${variant.name}: ${variant.size} bytes`));
    }
    if (largest && variants.length > 1) {
      sections.push(`<p>Largest variant: <code>${escape(largest.name)}</code> (${largest.size} bytes). Every value takes ${layout.size}.</p>`);
    }
  } else if (known && layout.element) {
    sections.push(`<p>${layout.element.count} elements of <code>${escape(layout.element.ty)}</code>, ${layout.element.size} bytes each.</p>`);
  } else if (!known && fields.length > 0) {
    sections.push(`<ul>${fields.map((f) => `<li><code>${escape(f.name)}: ${escape(f.ty)}</code></li>`).join("")}</ul>`);
  }
  if (layout.other_pointer) {
    const other = layout.other_pointer;
    sections.push(`<p>With ${other.pointer_bytes}-byte pointers: size ${other.size}, align ${other.align}.</p>`);
  }
  if (known && layout.size > CACHE_LINE) {
    sections.push(`<p class="legend">A line across a bar marks every ${CACHE_LINE} bytes, where a cache line starts.</p>`);
  }

  const style = `
    body { font-family: var(--vscode-font-family); color: var(--vscode-foreground); padding: 0 16px 16px; }
    h1 { font-size: 1.2em; font-family: var(--vscode-editor-font-family); }
    .where, .legend { color: var(--vscode-descriptionForeground); font-weight: normal; font-size: 0.85em; }
    .summary { font-family: var(--vscode-editor-font-family); }
    .row { margin: 10px 0; }
    .caption { font-size: 0.85em; color: var(--vscode-descriptionForeground); margin-bottom: 2px; }
    .bar { position: relative; height: 34px; border: 1px solid var(--vscode-panel-border); }
    .cell { position: absolute; top: 0; bottom: 0; box-sizing: border-box; overflow: hidden; white-space: nowrap;
      border-right: 1px solid var(--vscode-editor-background); font-family: var(--vscode-editor-font-family);
      font-size: 0.85em; line-height: 34px; text-align: center; }
    .cell.field { background: var(--vscode-charts-blue); color: var(--vscode-editor-background); }
    .cell.tag { background: var(--vscode-charts-purple); color: var(--vscode-editor-background); }
    .cell.hole { color: var(--vscode-foreground); background: repeating-linear-gradient(45deg,
      var(--vscode-charts-red) 0 2px, transparent 2px 7px); }
    .cell.unused { background: repeating-linear-gradient(45deg,
      var(--vscode-panel-border) 0 1px, transparent 1px 7px); }
    .line { position: absolute; top: -4px; bottom: -4px; width: 0; border-left: 1px dashed var(--vscode-foreground); }
    table { border-collapse: collapse; margin-top: 12px; font-family: var(--vscode-editor-font-family); }
    th, td { text-align: right; padding: 2px 12px 2px 0; }
    th:last-child, td:last-child { text-align: left; }
    tr.hole td { color: var(--vscode-charts-red); }
    code { font-family: var(--vscode-editor-font-family); }
  `;
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline';">
<title>${escape(layout.name)}</title>
<style>${style}</style>
</head>
<body>
${sections.join("\n")}
</body>
</html>
`;
}
