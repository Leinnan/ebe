# Yarn Spinner for Ebe

A machine in Ebe that runs [Yarn Spinner](https://www.yarnspinner.dev) dialogues: lines,
options, `<<commands>>`, functions, `$variables`, line tags and markup. The compiling is
left to Yarn Spinner's own compiler, ahead of time, so `.yarn` files written for Yarn
Spinner 2 and later run unchanged.

```toml
[dependencies]
yarn = { path = "../../vendor/yarn" }
```

```rust
use yarn::{Dialogue, Event, Project, Value};

let project = Arc::new(Project::from_json(include_str("dialogue.json"))?);
let mut dialogue = Dialogue::new(project.share());
let wolves = |_args: [Value]| -> Result<Value, Error> { Ok(Value::Number(3.0)) };
dialogue.add_function("wolves", wolves);
dialogue.set_node("Start")?;
loop {
    for event in dialogue.advance()?.into_iter() {
        match event {
            Event::Line(line) => println("{}", line.text()),
            Event::Command(command) => println("({})", command.name),
            Event::Options(options) => dialogue.select_option(0)?,
            Event::DialogueComplete => return Ok(()),
            _ => {}
        }
    }
}
```

## Compiling dialogues

`yarn-compile` is a small Rust program over the `yarnspinner` compiler crate (its `serde`
feature). It is kept with the game that uses it rather than here, since it builds against
that game's copy of the crate:

```sh
yarn-compile --functions functions.json -o dialogue.json dialogue.yarn more.yarn
```

It writes one JSON file: the program as `serde` writes `yarnspinner_core::Program`, every
line with its text, node, file, line number and hashtags, and the compiler's warnings.
`functions.json` declares the functions the game adds, so the compiler can check their
calls:

```json
[{"name": "wolves", "params": [], "returns": "number"},
 {"name": "have_item", "params": ["string"], "returns": "bool"}]
```

## The parts

- `Project::from_json` loads a compiled program, checking every instruction and resolving
  its labels once. `with_texts("pl", texts)` adds a translation by line id (a spreadsheet's
  ids may leave out the `line:`). `node_names`, `node_tags`, `node_header`, `line` and
  `line_ids` say what is in it.
- `Dialogue::new(project)` runs one. `set_node` picks a node; `advance` runs until there is
  a line, options or a command for the game and returns the events on the way
  (`NodeStart`, `Line`, `Options`, `Command`, `NodeComplete`, `DialogueComplete`, and
  `LineHints` when asked for). `select_option` answers options; an option whose `<<if>>`
  failed is offered as unavailable and cannot be picked. `stop` ends it.
- Variables are kept in a `MemoryStorage`, which is `#[reflect]`, so a save keeps it as it
  is (`memory`, `set_memory`); `with_storage` keeps them in the game's own state instead,
  through the `Storage` trait. `variable` and `set_variable` read and write one, falling
  back on the value the program declares.
- The standard functions are there: the operators, `string`, `number`, `bool`,
  `format_invariant`, `random`, `random_range`, `random_range_float`, `dice`, `round`,
  `round_places`, `floor`, `ceil`, `inc`, `dec`, `decimal`, `int`, `visited` and
  `visited_count`. `add_function` adds the game's (or replaces a standard one).
- A `Line` has its id, its text with markup taken out, its attributes (`[wave]`,
  `[b]`, the `character` who says it), the values put in for its `{0}`, and its hashtags.
  `select`, `plural`, `ordinal` and `nomarkup` markers are done; plural cases follow the
  CLDR rules of the dialogue's language (English, Polish, Russian, Ukrainian, Belarusian,
  Czech, Slovak, French and Portuguese written out; Chinese, Japanese, Korean and the like
  with only `other`; other languages counted as English).
- A `Command` is the text of a `<<command>>` split at spaces, double-quoted runs kept
  whole.

## Where it differs from Yarn Spinner

Text positions count characters, not grapheme clusters, and lines are not normalised to
NFC. Plural rules are written out rather than taken from ICU. A plural marker with no text
for the case falls back to its `other`, and `\%` in its text is a `%`. When `<<jump>>`
moves to another node, `NodeComplete` names the node left, not the one jumped to. `random`
and `dice` are seeded (`Dialogue::seed`), so runs repeat.

[`examples/village`](examples/village/main.ebe) plays a dialogue in the
terminal, with a function, a command, markup, an unavailable option and a second visit that
remembers the first.
