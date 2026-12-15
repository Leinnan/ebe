# Writing style

This guide covers every text the website publishes: the pages in `site/src`, the guides in
`docs/`, `README.md`, `CHANGELOG.md`, `skills/ebe/SKILL.md`, and the doc comments in
`core/` and `vendor/` that become the API reference. `npm run prose` in `site/` checks the
rules that a script can check.

## The reader

Write for a programmer who is new to Ebe and arrived from a search or a link. They know
what a compiler, a struct and a pointer are. They may not know Rust. They read one section,
not the whole page.

## Sentences

- Put one main fact in each sentence. Aim for 25 words; go past 30 only for a list.
- Use normal English word order: subject, verb, object.
- Use a colon only to introduce a list, a code block or an example. Do not use a colon or
  a semicolon to join two clauses. Write two sentences.
- Do not drop the verb. "`ebe build --bin editor` builds only that program", not
  "`ebe build --bin editor` only that one."
- Make the referent of "it", "its" and "they" obvious. When in doubt, repeat the noun.
- Use parentheses for a short aside, at most one per sentence, never nested.

## Words

Use the standard term of the field, and define it in a few words the first time a page
uses it. A reader who does not know the term can look it up; a reader who knows it will
not recognize a paraphrase, and search will not find one.

| Write | Not |
| --- | --- |
| returns | gives, gives back, hands out, comes back with, answers |
| sets, accepts, takes an argument | says |
| `true` / `false`, returns whether | says yes / no |
| reports, records, notifies | says, tells |
| identifies, distinguishes | tells apart |
| frees (memory), releases (a lock, a handle) | gives back, lets go of |
| panics; fails with `ErrorKind::X`; an error | goes wrong; a mistake |
| yields (iterators) | makes |
| per frame, per vertex | a frame, a vertex |
| ambient occlusion | the light from all around that corners do not get |
| ambient light | light from all around |
| temporal anti-aliasing | frames joined over time |
| image, frame | picture |
| the previous frame | the frame before |
| material kind, shader parameter | look; what a material reads |
| sound, voice | playing |
| slice | view (for `[T]`) |
| transparent | see-through |
| monomorphized | made once per type |

Avoid these constructions. Each has a plain replacement.

| Avoid | Example | Write |
| --- | --- | --- |
| "what X …" as a definition | "What the renderer did since `begin`." | "Statistics for the frame since `begin`." |
| an object that "says", "knows" or "wants" | "`#[cfg]` knows the two systems" | "`#[cfg]` accepts `os = "ios"` and `os = "android"`" |
| "of its own" | "a stack of a size of its own" | "a stack of the given size" |
| "as it is", "as they are" | "intensities move over as they are" | "intensities need no change" |
| "as X did" to define Ebe | "runs the frame loop as raylib did" | "runs the frame loop: input, update, draw" |
| "a" meaning "per" | "one allocation a material a frame" | "one allocation per material per frame" |
| doubled possessives | "the archive of the package of the dependency" | "the dependency's archive" |

Comparisons with Rust, raylib or Bevy belong in the porting guides and in a sentence that
starts "Unlike Rust, …". Do not use another library as the only definition of an Ebe API.

## Marketing language

The pages make claims with numbers and examples, not adjectives. Do not use:

- "zero X" ("zero ceremony", "zero-boilerplate", "zero-cost"), "first-class",
  "batteries included", "seamless", "effortless", "powerful", "robust", "blazing",
  "lightning-fast", "instant", "AI-native", "out of the box", "under the hood",
  "real-world" as praise, "honest", "parity", "turnkey", "lightweight".
- Contrasts of the form "X, not Y" or "X—not Y" as a slogan.
- Groups of three adjectives or three clauses chosen for rhythm.
- Em dashes. Use a period, a comma, a colon before a list, or parentheses.
- "&" in prose or headings. Write "and".
- Arrows in link text ("Read the guide →"). The link is enough.
- A closing sentence that restates the section.

Each page states a claim once. Link to the page that holds the proof instead of repeating it.

## Numbers

- Every performance figure names its workload: "48 ms to patch one function in a 500-line
  program", not "~48 ms".
- On the site, figures come from `loadBenchmarks()` in `site/src/lib/benchmarks.ts`. Do not
  type a measured number into a page.
- Put a space between a number and its unit: `78 ms`, `8 MiB`. Use MiB and GiB for sizes in
  binary units.
- Spell out numbers below ten in prose ("three targets"), except with units.

## Spelling and names

Use American spelling in prose: color, center, behavior, initialize, optimize, license
(noun and verb), gray, neighbor, canceled, meter. Identifiers in code are American too, so
prose and code agree.

| Write | Not |
| --- | --- |
| SDL3 | SDL 3 |
| WebGPU, WebAssembly | Web GPU, WASM (in prose) |
| Cargo (the tool), `cargo` (the command) | cargo in prose |
| Git | git (in prose) |
| arm64, x86-64 | aarch64, x86_64 (outside code) |
| macOS, iOS | MacOS, IOS |
| hot reload (noun), hot-reload (adjective) | hot-reloading, hot patching (use "patch" for one patch) |
| the core library, `core` | std, the standard library |
| Ebe | EBE, ebe (except the command `ebe`) |

## Headings

- Sentence case: "Install the compiler", not "Install The Compiler".
- A heading says what the section is about. "How ebegine differs from raylib", not
  "What is different in kind".
- Every page and every language chapter starts with one or two sentences that say what the
  page covers and who it is for, before the first heading.

## Lists and tables

- Use a table when items share the same attributes (name, default, meaning).
- A list item that runs past three sentences is a paragraph. Give it a heading.
- Do not start every bullet with a bold label. Use a bold label only in a list of terms.

## Doc comments

The first sentence is the summary. The API reference shows it in tables and search
results.

- Functions: a verb in the third person. "Returns the number of elements." "Draws a sphere
  centered on `center`." For a function that returns `bool`: "Returns whether the button
  was clicked this frame."
- Types, fields and constants: a noun phrase. "A growable array stored on the heap."
- Then, as needed and in this order, each starting on a new line:
  - `Returns` when the summary does not already say it.
  - `Panics` when the function can panic. Every `#[track_caller]` function says when.
  - `Errors` for each `ErrorKind` or error variant and its cause.
  - Ownership or cost when it matters ("Allocates.", "O(n).").
  - An example for anything whose use is not obvious from the signature. Mark results
    with `// =>` and printed output with `// Output:`.

```ebe
/// Removes the element at `index` and returns it, shifting later elements left.
///
/// Panics if `index` is out of bounds.
///
/// ```ebe
/// let mut v: Vec<i32> = Vec::new();
/// v.push(1);
/// v.push(2);
/// v.remove(0)   // => 1
/// v.len()       // => 1
/// ```
pub fn remove(&mut self, index: usize) -> T {
```

## Package overviews

The `//!` block of a package is its landing page. It contains, in order:

1. One sentence on what the package is for.
2. What it wraps and at which version, for a vendored C or Rust library.
3. The three to six types or functions to start with, linked.
4. A short example that `ebe test --doc` runs.
5. Further sections with headings, if needed.

## Changelog entries

- Group entries by month, newest first. Inside a month use these headings in this order:
  Breaking, Added, Changed, Fixed, Faster.
- Start each entry with its area: Language, CLI, Core, Tools, Platforms, or the package
  name (`ebegine`, `raylib`).
- Say what a user can now do or must change, in at most 40 words. Link to the guide for
  details. Leave out how it is implemented.

```markdown
### Breaking

- CLI: traces use a new binary `.ebetrace` format. Record traces made by earlier versions
  again. See [trace format](docs/trace-format.md).
```
