import assert from 'node:assert/strict';
import test from 'node:test';
import {
  astroUnits,
  compareWithBaseline,
  countHits,
  docCommentUnits,
  groupOf,
  isTitleCase,
  kindOf,
  lintSource,
  markdownUnits,
  splitSentences,
} from '../scripts/prose-lint.mjs';

const rulesOf = (file, source) => lintSource(file, source).map((h) => h.rule);

test('markdown units leave out code blocks, inline code and link targets', () => {
  const units = markdownUnits(
    [
      '# Install the compiler',
      '',
      'Run `colour --behaviour` and read [the guide](docs/colour.md).',
      '',
      '```ebe',
      'let colour = 1; // behaviour',
      '```',
      '',
      '| Flag | Meaning |',
      '| --- | --- |',
      '| `--x` | Sets the colour. |',
    ].join('\n'),
  );
  assert.deepEqual(
    units.map((u) => [u.line, u.text]),
    [
      [1, 'Install the compiler'],
      [3, 'Run CODE and read [the guide].'],
      [9, 'Flag'],
      [9, 'Meaning'],
      [11, 'Sets the colour.'],
    ],
  );
  assert.equal(units[0].heading, true);
  assert.ok(units.some((u) => u.text === 'Sets the colour.' && u.line === 11));
  assert.ok(!units.some((u) => u.text.includes('let colour')));
  assert.ok(!units.some((u) => u.text.includes('docs/colour.md')));
});

test('doc comment units keep their source lines and skip code examples', () => {
  const source = [
    'use core::io;',
    '',
    '/// Returns the colour of the pixel.',
    '///',
    '/// ```ebe',
    '/// let colour = image.get(0, 0); // what a colour says',
    '/// ```',
    'pub fn get(&self, x: i32, y: i32) -> Color {',
    '    // not a doc comment: colour',
    '}',
  ].join('\n');
  const units = docCommentUnits(source);
  assert.deepEqual(
    units.map((u) => [u.line, u.text]),
    [[3, 'Returns the colour of the pixel.']],
  );
});

test('Astro units come from markup, text attributes and frontmatter strings, not classes or code', () => {
  const source = [
    '---',
    "const caption = 'Patches the running program — in place.';",
    "const code = `fn main() {\\n    println(\"hi\");\\n}`;",
    '---',
    '<section class="landing-section hero-grid">',
    '  <h2 class="section-title">Fast Dev Builds And Releases</h2>',
    '  <p class="lead">Builds with <code>ebe build</code>; links once.</p>',
    '  <img alt="The Alpine ibex mascot" src={img} />',
    '  <p>{caption}</p>',
    '</section>',
    '<style>.hero-grid { color: red; }</style>',
  ].join('\n');
  const units = astroUnits(source);
  const texts = units.map((u) => u.text);
  assert.ok(texts.includes('Patches the running program — in place.'));
  assert.ok(texts.includes('Fast Dev Builds And Releases'));
  assert.ok(texts.includes('Builds with CODE; links once.'));
  assert.ok(texts.includes('The Alpine ibex mascot'));
  assert.ok(!texts.some((t) => t.includes('landing-section') || t.includes('println') || t.includes('color: red')));
  assert.equal(units.find((u) => u.text.startsWith('Fast')).heading, true);
  assert.equal(units.find((u) => u.text.startsWith('Fast')).line, 6);

  const rules = rulesOf('site/src/components/landing/Example.astro', source);
  assert.ok(rules.includes('em-dash'));
  assert.ok(rules.includes('title-case'));
  assert.ok(rules.includes('semicolon'), 'inline code stays part of the sentence around it');
});

test('marketing rules catch stock phrases but leave ordinary uses alone', () => {
  const file = 'docs/example.md';
  assert.deepEqual(rulesOf(file, 'Familiar syntax with zero ceremony.'), ['zero-x']);
  assert.deepEqual(rulesOf(file, 'A no-op rebuild with zero modified files.'), []);
  assert.deepEqual(rulesOf(file, 'Batteries included and first-class tooling.'), ['hype', 'hype']);
  assert.deepEqual(rulesOf(file, 'Read the [guide →](docs/x.md).'), ['arrow-link']);
  assert.deepEqual(rulesOf(file, 'Rust & Bevy.'), ['ampersand']);
  assert.deepEqual(rulesOf(file, 'Use `a & b` for the bitwise and.'), []);
});

test('rules for the compressed style', () => {
  const file = 'core/example/example.ebe';
  const doc = (text) => rulesOf(file, `/// ${text}\npub fn f() {}`);
  assert.deepEqual(doc('What the renderer did since the last frame.'), ['what-definition']);
  assert.deepEqual(doc('What does this return?'), []);
  assert.deepEqual(doc('Drops the elements `keep` says no to.'), ['inanimate-says']);
  assert.deepEqual(doc('A stack of a size of its own.'), ['of-its-own']);
  assert.deepEqual(doc('Draws the see-through surfaces.'), ['paraphrase']);
  assert.deepEqual(doc('Its intensities move over as they are.'), ['as-it-is']);
  assert.deepEqual(doc('One allocation a material.'), ['a-for-per']);
  assert.deepEqual(doc('Runs once a frame.'), []);
  assert.deepEqual(doc('Takes the lock; waits otherwise.'), ['semicolon']);
  assert.deepEqual(doc('Runs the frame loop as raylib did.'), ['as-other-library']);
  assert.deepEqual(rulesOf('vendor/raylib/src/x.ebe', '/// Clamps the value as raylib does.\npub fn f() {}'), []);
});

test('British spelling is flagged in prose, never in code', () => {
  const file = 'docs/example.md';
  assert.deepEqual(rulesOf(file, 'The colour is normalised and centred.'), [
    'british-spelling',
    'british-spelling',
    'british-spelling',
  ]);
  assert.deepEqual(rulesOf(file, 'Set `colour` on [Color]; the color is centered.'), ['semicolon']);
  assert.deepEqual(rulesOf(file, 'The analyses show a premise and a promise.'), []);
});

test('long sentences, title case and units', () => {
  const long = `${'word '.repeat(41).trim()}.`;
  assert.deepEqual(rulesOf('docs/example.md', long), ['long-sentence']);
  assert.deepEqual(splitSentences('It runs, e.g. once. Then it stops.'), ['It runs, e.g once.', 'Then it stops.']);
  assert.ok(isTitleCase('Editor And Language Server Setup'));
  assert.ok(!isTitleCase('Install the Zed extension on macOS'));
  assert.ok(!isTitleCase('Building for iPhone and Android'));
  assert.deepEqual(rulesOf('docs/example.md', 'Rebuilds in 78ms with 8 KB of memory.'), ['units', 'units']);
  assert.deepEqual(rulesOf('docs/example.md', 'Rebuilds in 78 ms with 8 KiB of memory.'), []);
});

test('prose-allow comments silence one rule on one line', () => {
  const md = '<!-- prose-allow: em-dash -->\nA quotation — kept as written.';
  assert.deepEqual(rulesOf('docs/example.md', md), []);
  const page = "const x = 'ebe watch: a file changed; building'; // prose-allow: semicolon";
  assert.deepEqual(rulesOf('site/src/lib/showcase.ts', page), []);
});

test('files are grouped by package and checked against the baseline', () => {
  assert.equal(kindOf('docs/language/basics.md'), 'markdown');
  assert.equal(kindOf('site/src/pages/index.astro'), 'page');
  assert.equal(kindOf('site/src/lib/url.ts'), null);
  assert.equal(kindOf('core/vec.ebe'), 'doc');
  assert.equal(groupOf('core/vec.ebe'), 'core');
  assert.equal(groupOf('core/fs/fs.ebe'), 'core/fs');
  assert.equal(groupOf('vendor/raylib/src/models.ebe'), 'vendor/raylib');
  assert.equal(groupOf('vendor/ebegine/src/render/light.ebe'), 'vendor/ebegine/render');
  assert.equal(groupOf('docs/getting-started.md'), 'docs/getting-started.md');

  const generated = '// Generated from raylib.h; do not edit.\n/// Draws the colour.\npub fn f() {}';
  assert.deepEqual(lintSource('vendor/raylib/src/ffi.ebe', generated), []);

  const hits = [
    { file: 'core/fs/fs.ebe', rule: 'semicolon' },
    { file: 'core/fs/dir.ebe', rule: 'semicolon' },
    { file: 'docs/new.md', rule: 'em-dash' },
  ];
  const counts = countHits(hits);
  assert.deepEqual(counts, { 'core/fs': { semicolon: 2 }, 'docs/new.md': { 'em-dash': 1 } });
  assert.deepEqual(compareWithBaseline(counts, { 'core/fs': { semicolon: 2 } }), [
    { group: 'docs/new.md', rule: 'em-dash', count: 1, allowed: 0 },
  ]);
  assert.deepEqual(compareWithBaseline(counts, { 'core/fs': { semicolon: 3 }, 'docs/new.md': { 'em-dash': 1 } }), []);
});
