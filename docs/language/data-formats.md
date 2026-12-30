# Data formats

This chapter describes the five data formats of the core library: JSON, RON, TOML, CSV and
MessagePack. Each one reads and writes any `#[reflect]` type through its description (see
[Reflection](reflection.md)), so a type needs no extra code to be saved or loaded.

| Package | Format | Typical use |
|---|---|---|
| `core::json` | JSON | Web APIs, and data shared with other languages. |
| `core::ron` | RON (Rusty Object Notation) | Settings and game data shared with Rust programs. |
| `core::toml` | TOML 1.1 | Configuration and content files written by people. |
| `core::csv` | CSV | Tables exchanged with spreadsheets. |
| `core::msgpack` | MessagePack | Compact binary files and network messages. |

The packages name their functions alike. `to_string(&value)` writes a value as text and
`from_str::<T>(text)` reads one (CSV writes a slice of rows and reads a `Vec` of them).
MessagePack uses `to_vec` and `from_slice::<T>(bytes)` for bytes. `write` and `read` do the
same for a value known only by its `reflect::TypeInfo`. JSON, RON and TOML also have
`read_into`, which changes a value that already exists.

## Attributes the formats share

Attributes on a `#[reflect]` type, field or variant change how it appears in the text. An
attribute for one format is written inside the format's name, as in
`#[json(rename = "title")]` or `#[toml(skip)]`, and only that format reads it. `#[default]`
has no format name, and every format reads it.

| Attribute | Goes on | Effect | JSON | RON | TOML | CSV | MessagePack |
|---|---|---|---|---|---|---|---|
| `#[default]` | a field | A missing field gets its type's `Default::default()`. | yes | yes | yes | yes | yes |
| `#[default(value)]` | a field | A missing field gets the value that the argument's text describes, such as `#[default(2.5)]`, `#[default(Medium)]` or `#[default("text")]`. | yes | yes | yes | yes | yes |
| `#[default]` | a struct | Every missing field without its own default gets its value from the struct's `impl Default`. | yes | yes | yes | yes | yes |
| `rename = "other"` | a field or a variant | The field or variant has another name in the text. | yes | yes | yes | yes | yes |
| `rename_all = "camelCase"` | a struct or an enum | Renames all the fields of a struct, or all the variants of an enum, into the given case. | yes | no | yes | yes | yes |
| `skip` | a field | The field is not written. Reading ignores it in the text and gives the field its default. | yes | yes | yes | yes | yes |
| `skip_empty` | a field | The field is not written when it is empty. | no | no | yes | no | yes |
| `transparent` | a struct with one field | The struct is written and read as its one field. | no | no | yes | yes | yes |

Details of these attributes:

* The argument of `#[default(value)]` is read as RON text in JSON, RON and MessagePack, as a
  TOML value in TOML, and as the text of a cell in CSV. A `String` field takes the text
  itself, so `#[default("(0.8, 1.2)")]` on a `String` field gives it the text `(0.8, 1.2)`.
* `#[default]` with no argument on a field needs a type that implements `Default`.
* A field that is missing and has no default is `None` when it is an `Option`. Any other
  missing field is an error, except in CSV, where a missing `String` is empty.
* A skipped field takes its `#[default]` when it has one, and otherwise its type's
  `Default::default()`.
* `rename_all` accepts `snake_case`, `camelCase`, `PascalCase`, `kebab-case`,
  `SCREAMING_SNAKE_CASE`, `SCREAMING-KEBAB-CASE`, `lowercase` and `UPPERCASE`. The last two
  change the case of the letters and nothing else. `reflect::recase(name, case)` performs
  the same conversion.
* In JSON, `rename_all` on an enum renames the variants and not the fields inside them.
* The formats define empty differently for `skip_empty`. TOML leaves out an empty `Vec`,
  `String` or `Map`. MessagePack also leaves out other empty values, listed in
  [its section](#messagepack).

The attributes have the names and meanings of the Rust `serde` attributes of the same
names. `#[default(value)]`, `#[default]` on a field and `#[default]` on a struct correspond
to `#[serde(default = "f")]`, `#[serde(default)]` on a field and `#[serde(default)]` on a
struct. So types ported from Rust keep their attributes.

## JSON

`core::json` reads and writes JSON. It is written with `core::reflect` alone and works for
every `#[reflect]` type.

```ebe
use core::json;

#[reflect]
enum Shape { Dot, Circle(f64), Rect { w: f64, h: f64 } }

#[reflect]
struct Drawing {
    #[json(rename = "title")]
    name: String,
    shapes: Vec<Shape>,
    author: Option<String>,
}

fn main() {
    let text = "{\"title\": \"plan\", \"shapes\": [\"Dot\", {\"Circle\": 1.5}, {\"Rect\": {\"w\": 2, \"h\": 3}}]}";
    let drawing = json::from_str::<Drawing>(text).unwrap();
    println("{}", drawing.shapes.len());                           // 3
    println("{}", json::to_string(&drawing).unwrap());
    // {"title":"plan","shapes":["Dot",{"Circle":1.5},{"Rect":{"w":2.0,"h":3.0}}],"author":null}
}
```

| Ebe type | In JSON |
|---|---|
| struct | An object. |
| tuple, array, `Vec`, `Deque`, `Set`, `SortedSet`, `Heap` | An array. |
| `Box` | The value inside it. |
| `Option` | `null`, or the value it holds. |
| `()` | `null`. |
| `char` | A string of one character. |
| `Map` or `SortedMap` with text or integer keys | An object, with the keys sorted by their text. |
| enum variant without fields | Its name, as a string. |
| enum variant with fields | An object with the variant's name as its only member, as in `{"Circle": 1.5}`. A variant with several unnamed fields holds an array. |

* JSON reads `rename`, `rename_all`, `skip` and `#[default]` (see
  [the table above](#attributes-the-formats-share)). `#[json(alias = "old")]` on a field or
  a variant lets reading accept a second name too.
* Reading skips members that the type has no field for, and takes the last value of a
  member given twice. A missing `Option` reads as `None`. Any other member that is missing
  or does not fit is a `json::Error`, which has a `message`, the `line` and the
  `column` (counted in characters, both from 1) and the byte `offset`. It prints as
  `expected a string at line 3, column 14`.
* `json::read_into(text, reflect::of_mut(&mut value))` reads into an existing value. An
  object goes into a struct field by field, so the fields that the text leaves out keep
  their values. A member whose value does not fit its field leaves the field unchanged.
  `read_into` returns a list of those members, such as
  `width: expected a number at line 1, column 10`. Text that is not valid JSON to its end is
  an error and changes nothing. The same holds for `ron::read_into` and `toml::read_into`.
  `core::hot` uses it to pass a value to the next build of a program whose struct has
  changed.
* A float is written with the fewest digits that read back as exactly the same number. The
  decimal separator is always a period. Reading rejects values that overflow the
  destination float type, and writing rejects `NaN` and infinities.
* `to_string` writes compactly, without spaces or line breaks. `to_string_pretty(&value)`
  and `write_pretty(ref, &mut out)` put each member and element on its own line, indented
  four spaces per level. An empty array or object is `[]` or `{}`.
* Reading and writing reject excessive nesting. An error from `json::write` leaves the
  original contents of the output string intact.
* Raw pointers, functions and closures cannot be written. A `str`, a slice and a reference
  can be written but not read, because there is nothing for them to borrow from.

### JSON of unknown shape

`json::parse(text)` reads text that no type describes into a `json::Value`. Its variants are
`Null`, `Bool`, `Int` (a whole number that fits an `i64`), `Number`, `String`, `Array` and
`Object`, which keeps its members in the order they are written.

| Method | Returns |
|---|---|
| `get("name")` | The member with that name, or `None`. |
| `at(2)` | The element at that index, or `None`. |
| `find("result.items[1].name")` | The value at the end of the path, or `None`. |
| `as_bool`, `as_i64`, `as_f64`, `as_str`, `as_array`, `as_object` | The value as that type, or `None`. |
| `is_null`, `len` | Whether the value is `null`, and the number of elements or members. |

A `Value` prints as compact JSON, and `to_string` and `to_string_pretty` write it. It can
also be a field of a `#[reflect]` type, for the part of a message whose shape varies. With
`params: json::Value` in a `#[reflect] struct Request`, `json::from_str::<Request>(text)`
stores that part of the text in the field, and `request.params.find("to[1]")` reads from it.

## RON

`core::ron` reads and writes RON, the Rusty Object Notation that Rust programs write with
the `ron` crate and `serde`. It is built on `core::reflect` like `core::json`, and has the
same functions plus `to_string_pretty`. A file that a Rust program reads into its `serde`
types reads unchanged into `#[reflect]` types with the same fields, and the Rust program
can read back what Ebe writes.

```ebe
use core::ron;

#[reflect]
enum Shape { Dot, Circle(f64), Rect { w: f64, h: f64 } }

#[reflect]
struct Drawing {
    #[ron(rename = "title")]
    name: String,
    shapes: Vec<Shape>,
    #[default(1.0)]
    scale: f64,
    author: Option<String>,
}

fn main() {
    let text = "
        // the plan, as drawn
        Drawing(
            title: \"plan\",
            shapes: [Dot, Circle(1.5), Rect(w: 2, h: 3)],
        )";
    let drawing = ron::from_str::<Drawing>(text).unwrap();
    println("{} {}", drawing.shapes.len(), drawing.scale);        // 3 1.0
    println("{}", ron::to_string(&drawing).unwrap());
    // (title:"plan",shapes:[Dot,Circle(1.5),Rect(w:2.0,h:3.0)],scale:1.0,author:None)
    println("{}", ron::to_string_pretty(&drawing).unwrap());
}
```

`to_string_pretty` puts each field of a struct and each element of a list or a map on its
own line, indented four spaces per level. It keeps tuples on one line, as the `ron` crate
does:

```text
(
    title: "plan",
    shapes: [
        Dot,
        Circle(1.5),
        Rect(
            w: 2.0,
            h: 3.0,
        ),
    ],
    scale: 1.0,
    author: None,
)
```

| Ebe type | In RON |
|---|---|
| struct | `(field: value, ..)`, optionally with the struct's name in front, as in `Drawing(..)`. A struct without fields is `()`. Struct names are never written. |
| tuple, array | `(a, b)`. Reading also accepts `[a, b]`. |
| `Vec`, slice | `[a, b]`. |
| `Map` | `{key: value}`, with keys of any type, sorted by their text. |
| `Option` | `None` or `Some(value)`. |
| `()` | `()`. |
| `char` | `'c'`. |
| enum variant | Its name, followed by its fields as a tuple or a struct: `Dot`, `Circle(1.5)`, `Rect(w: 2.0, h: 3.0)`. |

* Text is written in `"quotes"` with Rust's escapes (`\n`, `\u{e9}`, `\x41` and others), and
  may span lines. A raw string, such as `r"C:\dir"` or `r#"say "hi""#`, has no escapes.
* An integer may have a sign (`+` too), `_` between digits, and a `0x`, `0o` or `0b`
  prefix.
* A float may have an exponent, and may be `inf`, `-inf` or `NaN`. It is written with the
  fewest digits that read back as the same number. An `f32` is written as an `f32`, so
  `0.1` is written as `0.1` and not as `0.10000000149011612`.
* Comments (`//` and `/* */`, which nest) and trailing commas are allowed everywhere.
* RON reads `rename`, `skip` and `#[default]` (see
  [the table above](#attributes-the-formats-share)).
* Reading skips fields that the type does not have. A field given twice is an error.
* A failure is a `ron::Error` with a `message` and the `line` and `column` where reading
  stopped, counted in characters from 1: ``expected a string, found `5` at line 1, column 9``.
* `ron::read_into(text, reflect::of_mut(&mut value))` reads into an existing value, struct
  field by field, as `json::read_into` does. `ron::write(ref, &mut out)`,
  `ron::write_pretty` and `ron::read(text, info)` work on values known only by their
  description.
* Reading and writing reject excessive nesting. An error from `ron::write` leaves the
  original contents of the output string intact.
* RON extensions (`#![enable(implicit_some)]` and the others) are refused.
* Raw pointers, functions and closures cannot be written. A `str`, a slice and a reference
  cannot be read.

## TOML

`core::toml` reads and writes TOML, the format of the configuration and content files that
Rust programs read with the `toml` crate and `serde`. It has the functions of `core::ron`,
with `to_string_styled` in place of `to_string_pretty`. It also reads a document without a
type, into a tree of `toml::Value`s in `toml::Table`s: `toml::parse(text)` reads one,
`toml::write_table(&table, &style)` writes one, and `table.at("item[3].stats.hp")` finds a
value in it.

```ebe
use core::toml;

#[reflect]
#[toml(tag = "type", rename_all = "snake_case")]
enum Effect { Heal { amount: i32 }, Light }

#[reflect]
struct Item {
    id: String,
    #[toml(rename = "worth")]
    price: u32,
    #[default(1.0)]
    weight: f32,
    #[toml(skip_empty)]
    #[default]
    tags: Vec<String>,
    effects: Vec<Effect>,
}

#[reflect]
struct Items {
    item: Vec<Item>,
}

fn main() {
    let text = "
# what the trader sells
[[item]]
id = \"bread\"
worth = 2
effects = [{ type = \"heal\", amount = 5 }]

[[item]]
id = \"torch\"
worth = 3
tags = [\"tool\"]
effects = [{ type = \"light\" }]
";
    let items = toml::from_str::<Items>(text).unwrap();
    println("{} {}", items.item.len(), items.item[0].weight);    // 2 1.0
    print("{}", toml::to_string(&items).unwrap());
}
```

```text
[[item]]
id = "bread"
worth = 2
weight = 1.0
effects = [{ type = "heal", amount = 5 }]

[[item]]
id = "torch"
worth = 3
weight = 1.0
tags = ["tool"]
effects = [{ type = "light" }]
```

The text is TOML 1.1, which includes TOML 1.0. Inline tables may span lines and end with a
comma, and strings accept the escapes `\e` and `\xHH`. Everything TOML forbids is an error,
reported with the `line` and `column` where reading stopped. Examples are a key or a table
given twice, a table added to an inline table, a date that is not in the calendar, and an
integer beyond 64 bits.

A `toml::Error` for a value that does not fit its type also has the `line` and `column`. The
message starts with the key path:

```text
server.ports[1]: the number does not fit in a `u16` at line 3, column 13
```

The column counts characters from 1. The place depends on the fault:

| Fault | Place |
|---|---|
| A wrong type, a number out of range, or a name that no variant has | The value. For a variant written as `{ Name = .. }`, the key. |
| A key that `deny_unknown_fields` refuses, or that does not fit the key type of a `Map` | The key. |
| A missing field or enum tag | The table that lacks it. |

The place of a table is its `[header]`, the `{` of an inline table, or the part of a dotted
key that made it. The root table has no header, so its place is line 1, column 1.

`toml::from_value` reads a `toml::Value`, which keeps no positions. Its errors have line and
column 0, so read from the text to get positions. Keeping no positions means that reading a
document that fits costs nothing for them. A failure reads the text a second time to find the
place.

| Ebe type | In TOML |
|---|---|
| struct | A table. |
| tuple, array, `Vec` | An array. |
| `Option` | The value it holds, or the key left out. A `None` inside an array cannot be written. |
| `Map` with text, integer, `char` or unit-variant keys | A table, with its keys in order (integers ordered by number). |
| date or time | A `toml::Value::Datetime` that holds its text. It reads into a `String` field. |
| enum variant without fields | Its name, as a string. |
| enum variant with fields | A table with the variant's name as its only key, `{ Circle = 1.5 }`, as the `toml` crate writes it. |

### TOML attributes

TOML reads `rename`, `rename_all`, `skip`, `skip_empty`, `transparent` and `#[default]` (see
[the table above](#attributes-the-formats-share)). For TOML, `#[default(value)]` reads its
argument as a TOML value: `#[default(1.5)]`, `#[default("text")]`. These attributes are
TOML's alone:

| Attribute | Goes on | Effect |
|---|---|---|
| `#[toml(flatten)]` | a field | A struct field's fields are read and written as keys of the table around it. A `Map` field marked `flatten` collects the keys that no other field took. |
| `#[toml(deny_unknown_fields)]` | a struct | A key that the struct has no field for is an error. Without it, such keys are skipped. |
| `#[toml(tag = "type")]` | an enum | The variant's name is kept in the `type` key of the variant's own table: `{ type = "heal", amount = 5 }`. |
| `#[toml(untagged)]` | an enum | A variant is written as its fields alone. Reading takes the first variant that the value fits. |

### TOML layout

A `toml::Style` controls the layout of written text:

* Plain keys come first. Then each table follows under a `[header]`, and each array of
  tables under `[[headers]]`.
* Tables inside those are written inline while they fit in `Style.width` characters (96 by
  default).
* Arrays are written on one line while they fit, and one element per line otherwise.
* `Style::new().stack("key")` always puts the array of that key one element per line.
* `.inline("key")` writes the document's array of tables of that key inline, one table per
  line.
* Text of several lines is written between `'''` or `"""`.

Comments are not kept. A program that rewrites a file it has read writes it in the layout
of its `Style`.

`toml::read_into` changes an existing value, struct field by field, and returns the keys
that did not fit, each with its line and column. `toml::to_value` and `toml::from_value`
convert between a value and a `toml::Value`, and `toml::parse_value("[1, 2]")` reads a single
value.

## CSV

`core::csv` reads and writes CSV the way spreadsheets and Rust's `csv` crate do. A
`csv::Reader` yields the records of a text one at a time, as
`Result<csv::Record, csv::Error>` items, and `reader.headers()` returns the headers.
`csv::records(text)` reads all records at once. A `csv::Writer` puts records together, and
quotes only the fields that need it.

For `#[reflect]` types, `csv::from_str::<T>` reads every record into a struct, with one field
for each column of the same name. `csv::to_string(rows)` writes a slice of structs, with
their field names as the headers.

```ebe
use core::csv;

#[reflect]
struct Line {
    id: String,
    text: String,
    #[default(1.0)]
    weight: f32,
    #[csv(rename = "note")]
    comment: Option<String>,
}

fn main() {
    let text = "id,text,note\nhello,\"Witaj, wędrowcze\",\nbye,Bywaj,curt\n";
    let lines = csv::from_str::<Line>(text).unwrap();
    println("{} {}", lines[0].text, lines[0].weight);    // Witaj, wędrowcze 1.0
    print("{}", csv::to_string(lines.as_slice()).unwrap());
    // id,text,weight,note
    // hello,"Witaj, wędrowcze",1.0,
    // bye,Bywaj,1.0,curt
}
```

### Reading CSV

A `csv::Options` value sets how a text is read. `csv::records_with(text, options)` and
`csv::from_str_with::<T>(text, options)` take one.

| Option | Effect |
|---|---|
| `delimiter(b';')` | The byte between fields. The default is `,`. |
| `quote(b'\'')` | The byte that quotes fields. The default is `"`. |
| `no_headers()` | The first record is data, and fields are matched to struct fields by position. |
| `flexible()` | Records may have different numbers of fields. Without it, every record must have as many fields as the first. |
| `trim(csv::Trim::All)` | Removes white space around fields. `Trim::Headers` trims only the headers and `Trim::Fields` only the other records. |
| `comment(b'#')` | A line that starts with this byte is a comment and is skipped. |

Reading is as lenient as the `csv` crate. Blank lines are skipped, and `\n`, `\r\n` and `\r`
all end a line. A quote that is never closed runs to the end of the text. A quote that
does not start a field is part of the field, as in `5" nail`. A byte order mark is dropped. A `csv::Error` reports the line where the failed record starts.

### Cells and fields

A cell can hold one of these types:

* a `bool` (`true` or `false`), a number, a `char` or a `String`
* an enum variant without fields, written as its name
* a `#[csv(transparent)]` struct of one field
* an `Option` of any of these, empty for `None`

An empty cell or a missing column gives the field its `#[default]`. With an argument, such
as `#[default(1.5)]`, the argument is the text of a cell. Next comes the struct's own
`Default`, when the struct is `#[default]`. Without either, an `Option` is `None`, a
`String` is empty, and any other type is an error. CSV also reads `rename`, `rename_all`
and `skip` (see [the table above](#attributes-the-formats-share)).

### Writing CSV

The `csv::Writer` quotes fields that contain the delimiter, the quote or a line break
(`csv::QuoteStyle::Necessary`). `quote_style` changes that to `Always`, `NonNumeric` or
`Never`, and `crlf()` ends records with `\r\n`. `csv::write_rows(rows, &mut writer,
headers)` and `csv::write_row(ref, &mut writer)` write typed rows through a writer that the
program created.

## MessagePack

`core::msgpack` writes `#[reflect]` values as compact bytes and reads them back. The bytes
match those that Rust's `rmp-serde` writes for `serde` types, so files and messages pass
between an Ebe program and a Rust one.

`msgpack::to_vec(&value)` writes a struct as an array of its fields in order, as
`rmp_serde::to_vec` does. `msgpack::to_vec_named` writes a map of field names instead. The
map is larger, but a program whose structs differ can still read it.
`msgpack::from_slice::<T>` reads either form.

```ebe
use core::msgpack;

#[reflect]
struct Header {
    version: u32,
    label: String,
    #[default]
    campaign: String,    // added in version 2
}

#[reflect]
struct HeaderV1 {
    version: u32,
    label: String,
}

fn main() {
    let old = msgpack::to_vec(&HeaderV1 { version: 1, label: String::from("Zacisze") }).unwrap();
    println("{} bytes", old.len());                       // 10 bytes
    let header = msgpack::from_slice::<Header>(old.as_slice()).unwrap();
    println("{} {:?}", header.label, header.campaign);   // Zacisze ""
}
```

| Ebe type | In MessagePack |
|---|---|
| integer | The fewest bytes that hold the value. |
| `f32`, `f64` | Four bytes and eight bytes. |
| `None`, `()` | nil. |
| `Some(x)` | `x` alone, so `Some(None)` reads back as `None`. |
| `char`, `String` | Text. |
| `Vec<u8>` | An array of numbers, or binary data when marked `#[msgpack(bytes)]`. Reading accepts either form. |
| struct | An array of its fields (`to_vec`), or a map from field names to values (`to_vec_named`). |
| enum variant without fields | Its name. |
| enum variant with fields | A map from its name to the field, to an array of the fields, or to the fields of a record as a struct's fields are written. Reading also accepts a variant's number, as older writers wrote it. |
| `Map` | A map, with its keys sorted so the same map always produces the same bytes. |

* A struct read from an array that is too short gives the fields at its end their
  `#[default]`. Without one, they take the struct's own `Default` when the struct is
  `#[default]`, or `None`. So a struct can gain fields at its end and still read data
  written before.
* Reading skips array elements past the struct's fields, and map keys that it has no field
  for.
* MessagePack reads `rename`, `rename_all`, `skip`, `skip_empty`, `transparent` and
  `#[default]` (see [the table above](#attributes-the-formats-share)). `rename` and
  `rename_all` name variants, and name fields only when they are written in maps.
* `#[msgpack(skip)]` fields are neither written nor read.
* `#[msgpack(bytes)]` on a `Vec<u8>` field writes binary MessagePack data instead of an
  array of integers. Reading also decodes binary data directly into `Vec<u8>`.
* Encoding or decoding an enum variant marked `#[reflect(skip)]` returns an error.
* `#[msgpack(skip_empty)]` leaves a field out when it is empty: `None`, a collection with
  nothing in it, zero, `false`, or a struct whose fields are all empty. In an array this
  removes the element, so use it only on fields at the end of a struct.
* `#[msgpack(transparent)]` writes a struct of one field as that field, as `serde` writes a
  newtype.
* `msgpack::Value` holds any MessagePack value. `msgpack::parse(bytes)` reads one, and
  `value.get("key")`, `value.at(0)` and `to_bytes()` work on it. A `Value` prints in a form
  close to JSON, for inspecting a file.
* A `msgpack::Reader` reads values one at a time with `head`, `skip` and `value`.
  `msgpack::read_from(&mut reader, info)` reads the next value as a type, for several values
  in a row. The `write_*` functions write values by hand.
