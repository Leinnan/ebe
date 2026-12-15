// The page of "Ebe: Show Memory Layout", from answers shaped as the language server's
// `ebe/typeLayout` gives them (the JSON of `ebe inspect layout --format json`).

import assert from "node:assert/strict";
import { test } from "node:test";

import { layoutHtml } from "../src/layoutView.ts";

const field = (name, ty, offset, size, align, padding_after = 0) => ({ name, ty, offset, size, align, padding_after });

const sample = {
  name: "Sample",
  path: "root::Sample",
  kind: "struct",
  file: "src/main.ebe",
  line: 1,
  status: { state: "known" },
  size: 24,
  align: 8,
  pointer_bytes: 8,
  fields: [field("flag", "bool", 0, 1, 1, 7), field("next", "*u8", 8, 8, 8), field("small", "u8", 16, 1, 1, 7)],
  padding: { total: 14, avoidable: 8 },
  best_order: { fields: ["next", "flag", "small"], size: 16 },
  other_pointer: { pointer_bytes: 4, size: 12, align: 4 },
};

test("a struct is drawn to scale, as declared and reordered", () => {
  const html = layoutHtml(sample);
  assert.match(html, /<h1>struct Sample <span class="where">src\/main\.ebe:1<\/span><\/h1>/);
  assert.match(html, /size 24, align 8, padding 14 \(58%\)/);
  // `next` is the second third of the struct; the hole after `flag` starts at byte 1
  assert.match(html, /class="cell field" style="left:33\.333%;width:33\.333%" title="next: \*u8, offset 8, size 8, align 8"/);
  assert.match(html, /class="cell hole" style="left:4\.167%;width:29\.167%" title="7 bytes of padding at offset 1"/);
  // reordered: `next` first, then the two bytes, then padding up to 16
  assert.match(html, /reordered: 16 bytes/);
  assert.match(html, /class="cell field" style="left:0\.000%;width:33\.333%" title="next: /);
  assert.match(html, /title="small: u8, offset 9, size 1, align 1"/);
  assert.match(html, /title="6 bytes of padding at offset 10"/);
  assert.match(html, /Reorder to 16 bytes: <code>next, flag, small<\/code>/);
  assert.match(html, /With 4-byte pointers: size 12, align 4\./);
  assert.match(html, /<tr class="hole"><td>1<\/td><td>7<\/td><td>\(padding\)<\/td><\/tr>/);
  // nothing runs in the page
  assert.doesNotMatch(html, /<script/);
});

test("a fixed order is said, and not drawn another way", () => {
  const html = layoutHtml({ ...sample, order_fixed: "keep_order" });
  assert.match(html, /would take 16 bytes, but the order is fixed: it is marked `#\[keep_order\]`\./);
  assert.doesNotMatch(html, /reordered:/);
});

test("an enum has a bar for each variant, and a large type its cache lines", () => {
  const html = layoutHtml({
    name: "Message",
    kind: "enum",
    status: { state: "known" },
    size: 264,
    align: 8,
    pointer_bytes: 8,
    tag: { offset: 0, size: 4 },
    variants: [
      { name: "Quit", size: 4 },
      { name: "Frame", size: 260, fields: [field("0", "[u8; 256]", 4, 256, 1)] },
    ],
  });
  assert.match(html, /Quit: 4 bytes/);
  assert.match(html, /title="260 bytes this variant does not use"/);
  assert.match(html, /Largest variant: <code>Frame<\/code> \(260 bytes\)\. Every value takes 264\./);
  assert.equal(html.match(/a cache line starts at byte 64"/g).length, 2);
  assert.match(html, /a cache line starts at byte 256"/);
});

test("a type without a layout says why, and names are escaped", () => {
  const html = layoutHtml({
    name: "Pair<A, B>",
    kind: "struct",
    status: { state: "depends_on", params: ["A", "B"] },
    size: 0,
    align: 1,
    pointer_bytes: 8,
    fields: [field("first", "Vec<A>", 0, 0, 1)],
  });
  assert.match(html, /<h1>struct Pair&lt;A, B&gt;<\/h1>/);
  assert.match(html, /layout depends on A, B/);
  assert.match(html, /<li><code>first: Vec&lt;A&gt;<\/code><\/li>/);
  assert.doesNotMatch(html, /class="bar"/);
});
