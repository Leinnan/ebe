# i18n for Ebe

Translations from CSV tables, read the way bevy_mev_i18n reads them, written in Ebe with no
dependencies beyond `core`.

```toml
[dependencies]
i18n = { path = "../../vendor/i18n" }
```

The first column holds the keys; every later column whose header is a language code (`en`,
`pl`, `pt-BR`) holds that language's texts. Other columns, such as a `Context` column for
translators, are ignored. Cells are trimmed, and an empty cell means no translation.

```csv
key,Context,en,pl
play,menu button,Play,Graj
hits,,{who} hits for {n},{who} zadaje {n}
enemies_one,,{n} enemy,{n} wróg
enemies_other,,{n} enemies,
enemies_few,,,{n} wrogowie
enemies_many,,,{n} wrogów
```

```rust
use i18n::{Catalog, Translator};

let catalog = Catalog::from_csv(text.as_str())?;
let mut t = Translator::for_system(catalog);    // the system's or the browser's language
let label = t.t("play");                        // "Graj" for a Polish player
let line = t.t_args("hits", [("who", "Ghul"), ("n", "12")].as_slice());
let count = t.t_n("enemies", 3, [].as_slice()); // "3 wrogowie"
```

- **Fallbacks.** A key missing in the language comes from the first language of the table;
  a key missing everywhere comes back as itself, and `Translator::missing()` lists such keys
  for translators. A label is never blank.
- **Regions.** `pl-PL` finds the `pl` column when there is no `pl-PL` one.
- **Plural forms** are kept under `key_one`, `key_few`, `key_many` and `key_other`, chosen by
  the CLDR rule of the language: Polish, Russian and Ukrainian have three forms, every other
  language counts as English does.
- **Layers.** `Catalog::merge_csv` lays another table over the first: new keys and languages
  are added, its texts replace those there, its empty cells change nothing.

[`examples/phrasebook`](examples/phrasebook/main.ebe) prints a few messages from a
table in English, Polish or German.
