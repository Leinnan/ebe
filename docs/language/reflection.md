# Reflection

A program can ask what a type is made of. Mark the type `#[reflect]`, and `type_info::<T>()`
returns its description: a `&reflect::TypeInfo` that the compiler wrote as read-only data.
Nothing is built when the program runs, and a type nobody asks about costs nothing.

```ebe
use core::reflect;

/// A player in the game.
#[reflect]
struct Player {
    /// Shown on the scoreboard.
    name: String,
    #[range(min = 0, max = 100)]
    hp: i32,
}

fn main() {
    let info = type_info::<Player>();
    println("{} is {} bytes: {}", info.name, info.size, info.doc);
    for f in info.fields {
        println("  {}: {} at {}", f.name, f.ty.name, f.offset);   // name: String at 0, hp: i32 at 24
    }
    let range = info.fields[1].attr("range").unwrap();
    println("{}", range.get("max").unwrap());                     // 100
}
```

| `TypeInfo` | |
|---|---|
| `name`, `path` | `Vec<Player>`, and the same with packages: `Vec<game::Player>`. Types of the root package and of `core` itself stand without one. `type_name::<T>()` gives `path` for any type. |
| `id` | A number made from the type's packages and names, the same in every build and different for every type: what `type_id::<T>()` gives for any type. |
| `kind` | `Bool`, `Int`, `Uint`, `Float`, `Char`, `Str`, `Unit`, `Struct`, `Tuple`, `Enum`, `Option`, `String`, `List` (a `Vec`), `Map`, `Array`, `Slice`, `Ref`, `Pointer`, `Opaque` (a function or a closure). |
| `size`, `align` | As `size_of` and `align_of` give them. |
| `fields` | Of a struct or a tuple: `name`, `ty`, `offset`, `is_pub`, `doc`, `attrs`. A tuple's fields are `_0`, `_1`, .. |
| `variants` | Of an enum: `name`, `value` (the number it casts to), `kind` (`Unit`, `Tuple`, `Record`), `fields`, `doc`, `attrs`. A value of the enum starts with a `u32` that is the position of its variant. |
| `args` | The types it is made from: the element of a `Vec`, array, slice or reference, the key and value of a `Map`, the type arguments of a struct or enum. |
| `len` | The length of an array. |
| `doc` | The `///` comment above the type. |
| `attrs` | The attributes written on the type other than the compiler's own (`attr(name)` finds one). |

* Every type has exactly one description, so `a.is(b)` (or `a == b`) tells whether two
  descriptions are of the same type.
* Numbers, `bool`, `char`, `str`, `()`, references, slices, arrays, tuples, `String`, `Vec`,
  `Map`, `Option` and `Result` can always be described, when what they hold can be. Raw
  pointers, functions and closures are described without looking inside.
* A struct or enum must be marked `#[reflect]`, and so must the structs and enums in its
  fields; a field of a type that is not is an error where the `#[reflect]` type is declared.
  Private fields are described like public ones.
* In generic code `type_info::<T>()` works for a bare `T`. Whether `T` can be described is
  checked when the function is used with a concrete type, as for `.clone()`.
* A `#[reflect]` type, its fields and its variants can carry attributes the compiler gives
  no meaning to: `#[name]`, `#[name("text")]` or `#[name(key = "text", flag, limit = 3)]`.
  `info.attr("name")` or `field.attr("name")` finds one and `attr.get("key")` reads a
  value, as text; a bare literal has the key `""`. The names of the compiler's own
  attributes cannot be used. `core::cli` reads its arguments this way.

## Values through their descriptions

`core::reflect` reads, changes and builds values of any described type. This is what a
serializer or an inspector is written with.

```ebe
use core::reflect;
use core::reflect::{Builder, Value};

fn main() {
    let mut p = Player { name: String::from("Ada"), hp: 7 };

    let r = reflect::of(&p);                                       // a reflect::Ref
    println("{}", r.field("hp").unwrap().as_i64().unwrap());       // 7

    let m = reflect::of_mut(&mut p);                               // a reflect::Mut
    m.field("hp").unwrap().set_i64(8).unwrap();
    m.field("name").unwrap().set_str("Grace").unwrap();

    let info = type_info::<Player>();
    let mut built = Builder::new(info).unwrap();
    built.set_named("hp", Value::of(9)).unwrap();
    built.set_named("name", Value::of(String::from("Edsger"))).unwrap();
    let q = built.finish().unwrap().take::<Player>().ok().unwrap();
    println("{} {}", p, q);          // Player { name: Grace, hp: 8 } Player { name: Edsger, hp: 9 }
}
```

| | |
|---|---|
| `reflect::of(&value)` | A `Ref`: a value and its description, for reading. `info`, `kind`, `as_i64`, `as_u64`, `as_f64`, `as_bool`, `as_char`, `as_str` (a `str` or a `String`), `as_address` (a raw pointer), `fields`, `field(name)`, `field_at(i)`, `variant` (the one an enum holds), `some` (what an `Option` holds), `len` and `at(i)` (a `Vec`, an array, a slice), `entries` and `get(key)` (a `Map`), `deref` (a reference), `downcast::<T>()`, `to_value` (a copy). `{}` prints the value. |
| `reflect::of_mut(&mut value)` | A `Mut`, for writing: `field`, `field_at`, `at`, `some`, `get` and `downcast::<T>()` as above, and `set_i64`, `set_u64`, `set_f64`, `set_bool`, `set_char`, `set_str` (a `String`), `set(value)`, `push(value)` (a `Vec`), `insert(key, value)` (a `Map`). |
| `Value` | A value of any described type in a box of its own. `Value::of(x)`, `take::<T>()` (the box comes back as the `Err` when `T` is not its type), `from_i64(info, n)`, `from_u64`, `from_f64`, `from_bool`, `from_char`, `from_str` (a `String`), `unit`, `list(info)`, `map(info)`, `none(info)`, `some(info, inner)`, `default_of(info)` (what the type's `Default` gives; `info.has_default()` says whether it has one), `as_ref`, `as_mut`. |
| `Builder` | A struct, a tuple, an array or an enum variant being put together: `Builder::new(info)` or `Builder::variant(info, "Name")`, then `set(i, value)` or `set_named(name, value)` in any order, then `finish()`. |

* Every operation that can fail returns a `Result` with a `reflect::Error`; `message()` says
  what went wrong. A number that does not fit its type, a value of another type and a field
  left without a value are all refused, and nothing is changed.
* A `Value` or a `Builder` that is dropped destroys what it holds, each part once.
* A `Ref` or a `Mut` is like a reference: it is only good while the value it was made from
  is alive and has not moved.
* A `str`, a slice and a reference can be read but not built from parts: they borrow from
  something else. Give them whole, as `Value::of("text")`.

## JSON

`core::json` is written with `core::reflect` and nothing else, and works for every
`#[reflect]` type:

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

* A struct is an object; a tuple, an array and a `Vec` are arrays; an `Option` is `null` or
  its value; `()` is `null`; a `char` is a string of one character. A `Map` whose keys are
  text or integers is an object, written with its keys in order.
* An enum variant without fields is its name, and one with fields is an object with the
  name as its only member, as above. A variant with several unnamed fields holds an array.
* `#[json(rename = "other")]` gives a field or a variant another name in the text.
* Reading skips members the type has no field for, takes the last of a member given twice,
  and reads a missing `Option` as `None`. Anything else that is missing or does not fit is a
  `json::Error` with a `message` and the `offset` in the text.
* `json::read_into(text, reflect::of_mut(&mut value))` reads into a value that is already
  there: an object goes into a struct field by field, so the fields the text leaves out
  keep what they hold. A member whose value does not fit its field leaves the field alone,
  and the list it returns says which (`width: expected a number at byte 9`). This is how
  `core::hot` hands a value to the next build of a program whose struct has changed.
* A float is written with the fewest digits that read back as exactly the same number.
  The decimal separator is always a period. Reading rejects values that overflow the
  destination float type, and writing rejects `NaN` and infinities.
* Reading and writing reject excessive nesting. An error from `json::write` leaves the
  original contents of the output string intact.
* Raw pointers, functions and closures cannot be written; a `str`, a slice and a reference
  can be written but not read.

## RON

`core::ron` reads and writes RON, the Rusty Object Notation that Rust programs write with the
`ron` crate and `serde`. It is built on `core::reflect` like `core::json`, and has the same
functions plus `to_string_pretty`. A file that a Rust program reads into its `serde` types
reads unchanged into `#[reflect]` types with the same fields, and what Ebe writes reads back
there.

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

`to_string_pretty` puts each field of a struct and each element of a list or a map on a line
of its own, four spaces in a level, and keeps tuples on one line, as `ron` does:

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

* A struct is `(field: value, ..)`, optionally with its name in front (`Drawing(..)`); one
  without fields is `()`. A tuple and an array are `(a, b)`, and are read from `[a, b]` too.
  A `Vec` and a slice are `[a, b]`. A `Map` is `{key: value}` with keys of any type, written
  in the order of their text. An `Option` is `None` or `Some(value)`, `()` is `()`, and a
  `char` is `'c'`.
* An enum variant is its name, followed by its fields as a tuple or a struct: `Dot`,
  `Circle(1.5)`, `Rect(w: 2.0, h: 3.0)`.
* Text is in `"quotes"` with Rust's escapes (`\n`, `\u{e9}`, `\x41`, ..) and may span lines;
  a raw string, `r"C:\dir"` or `r#"say "hi""#`, has none. An integer may have a sign (`+`
  too), `_` between digits and a `0x`, `0o` or `0b` prefix. A float may have an exponent,
  and may be `inf`, `-inf` or `NaN`; it is written with the fewest digits that read back as
  the same number (an `f32` as an `f32`: `0.1`, not `0.10000000149011612`).
* Comments, `//` and `/* */` (which nest), and trailing commas are allowed everywhere.
* `#[ron(rename = "other")]` gives a field or a variant another name in the text.
* A field the text leaves out takes the value of its `#[default]`: its type's
  `Default::default()`, or with an argument the value that text is as RON:
  `#[default(2.5)]`, `#[default(Medium)]`, `#[default("(0.8, 1.2)")]` (a `String` field takes
  the text itself). `#[default]` on the struct takes every other missing field from the
  struct's own `impl Default`. They stand for `serde`'s `#[serde(default = "f")]`,
  `#[serde(default)]` on a field and `#[serde(default)]` on a struct. Without a default, a
  missing `Option` is `None` and any other missing field is an error.
* `#[ron(skip)]` leaves a field out of the text: it is not written, a field of that name in
  the text is skipped, and the field takes its default as if it were missing (its type's
  `Default` when it has no other).
* Reading skips the fields the type does not have; a field given twice is an error. A
  failure is a `ron::Error` with a `message` and the `line` and `column` (in characters,
  from 1) where reading stopped: `expected a string, found `5` at line 1, column 9`.
* `ron::read_into(text, reflect::of_mut(&mut value))` reads into a value that is already
  there, struct field by field, as `json::read_into` does. `ron::write(ref, &mut out)`,
  `ron::write_pretty` and `ron::read(text, info)` work on values known only by their
  description.
* Reading and writing reject excessive nesting. An error from `ron::write` leaves the
  original contents of the output string intact.
* Struct names are never written. RON extensions (`#![enable(implicit_some)]` and the
  others) are refused. Raw pointers, functions and closures cannot be written; a `str`, a
  slice and a reference cannot be read.

## TOML

`core::toml` reads and writes TOML, the format of configuration and content files that Rust
programs read with the `toml` crate and `serde`. It has the functions of `core::ron` (but
`to_string_styled` in place of `to_string_pretty`), and also a tree of `toml::Value`s in
`toml::Table`s for a document read without a type: `toml::parse(text)`,
`toml::write_table(&table, &style)`, `table.at("item[3].stats.hp")`.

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

* The text is TOML 1.1, so 1.0 too: inline tables may span lines and end with a comma, and
  strings know `\e` and `\xHH`. Everything TOML forbids is an error (a key or a table given
  twice, a table added to an inline table, dates not in the calendar, integers beyond 64
  bits), with the `line` and `column` where reading stopped.
* A struct is a table, a tuple, an array and a `Vec` are arrays, an `Option` is its value or
  the key left out (a `None` inside an array cannot be written), and a `Map` with text,
  integer, `char` or unit-variant keys is a table, written in the order of its keys (integers
  by number). A date or time is a `toml::Value::Datetime` holding its text, and reads into a
  `String` field.
* An enum variant without fields is its name as a string; one with fields is a table with
  the name as its only key, `{ Circle = 1.5 }`, as the `toml` crate writes it.
  `#[toml(tag = "type")]` on the enum puts the name in that key of the variant's own table,
  and `#[toml(untagged)]` writes the fields alone and reads the first variant that fits.
* `#[toml(rename = "other")]` on a field or a variant, `#[toml(rename_all = "camelCase")]` on
  a struct or an enum (also `snake_case`, `PascalCase`, `kebab-case`,
  `SCREAMING_SNAKE_CASE`, `SCREAMING-KEBAB-CASE`, and `lowercase` and `UPPERCASE`, which
  change the letters only, as `serde` does: `reflect::recase(name, case)`), `#[toml(skip)]`, `#[toml(skip_empty)]` (leave an
  empty `Vec`, `String` or `Map` out), `#[toml(flatten)]` (a struct's fields, or a `Map` of
  the keys nobody else took, as keys of the table around it), `#[toml(deny_unknown_fields)]`
  and `#[toml(transparent)]` stand for the `serde` attributes of the same names.
  `#[default]` works as for RON, with the argument read as a TOML value:
  `#[default(1.5)]`, `#[default("text")]`.
* `toml::Style` lays written text out: plain keys first, then each table under a `[header]`
  and each array of tables under `[[headers]]`, tables inside those inline while they fit in
  `Style.width` (96) characters, and arrays on one line while they fit, one element to a line
  otherwise. `Style::new().stack("key")` always puts the array of that key one element to a
  line, and `.inline("key")` writes the document's array of tables of that key inline, one
  table to a line. Text of several lines is written between `'''` or `"""`.
* Comments are not kept: a program that rewrites a file it reads writes it again in the
  layout its `Style` says.
* `toml::read_into` changes a value that is already there, struct field by field, and says
  which keys did not fit. `toml::to_value` and `toml::from_value` go between a value and a
  `toml::Value`, and `toml::parse_value("[1, 2]")` reads a single value.

## CSV

`core::csv` reads and writes CSV as spreadsheets and Rust's `csv` crate do. Records come from
a `csv::Reader` (an iterator of `Result<csv::Record, csv::Error>`, with the headers from
`reader.headers()`) or all at once from `csv::records(text)`, and a `csv::Writer` puts them
together, quoting only the fields that need it. For `#[reflect]` types, `csv::from_str::<T>`
reads every record into a struct, a field for each column of the same name, and
`csv::to_string(rows)` writes a slice of structs under their field names.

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

* `csv::Options` say how a text is read: `delimiter(b';')`, `quote(b'\'')`, `no_headers()`
  (then fields go by position), `flexible()` (records of different lengths; otherwise they
  must have as many fields as the first), `trim(csv::Trim::All)` (also `Headers` and
  `Fields`) and `comment(b'#')`. `csv::records_with(text, options)` and
  `csv::from_str_with::<T>(text, options)` take them.
* Reading is as lenient as the `csv` crate: blank lines are skipped, `\n`, `\r\n` and `\r`
  all end a line, a quote never closed runs to the end of the text, and a byte order mark
  is dropped. A `csv::Error` says at which line the record that failed starts.
* A cell is a `bool` (`true` or `false`), a number, a `char`, a `String`, an enum variant
  without fields (by its name), a `#[csv(transparent)]` struct of one field, or an `Option`
  of one of them, empty for `None`. An empty cell or a missing column takes the field's
  `#[default]` (with an argument, the text of a cell: `#[default(1.5)]`), then the struct's
  own `Default` when it is `#[default]`; an `Option` is `None` and a `String` is empty;
  anything else is an error. `#[csv(rename)]`, `#[csv(rename_all)]` and `#[csv(skip)]` work
  as for TOML.
* The `csv::Writer` quotes fields with the delimiter, the quote or a line break in them
  (`csv::QuoteStyle::Necessary`); `quote_style` changes that to `Always`, `NonNumeric` or
  `Never`, and `crlf()` ends records with `\r\n`. `csv::write_rows(rows, &mut writer,
  headers)` and `csv::write_row(ref, &mut writer)` write typed rows through a writer of
  your own.

## MessagePack

`core::msgpack` writes `#[reflect]` values as compact bytes and reads them back, byte for
byte as Rust's `rmp-serde` does for `serde` types, so files and messages pass between an Ebe
program and a Rust one. `msgpack::to_vec(&value)` writes a struct as an array of its fields
in order, as `rmp_serde::to_vec` does; `msgpack::to_vec_named` writes a map of their names
instead, larger but readable by a program whose structs differ. `msgpack::from_slice::<T>`
reads either.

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
    println("{} bytes", old.len());                       // 8 bytes
    let header = msgpack::from_slice::<Header>(old.as_slice()).unwrap();
    println("{} {:?}", header.label, header.campaign);   // Zacisze ""
}
```

* Integers take the fewest bytes that hold them, an `f32` four and an `f64` eight. `None` and
  `()` are nil and `Some(x)` is `x`, so `Some(None)` reads back as `None`. A `char` and a
  `String` are text; a `Vec<u8>` is an array of numbers, and also reads from binary data.
* A variant without fields is its name; one with fields is a map from its name to the field,
  an array of the fields, or the fields of a record as a struct's. Reading also takes a
  variant's number, as older writers gave it. A `Map` is a map, its keys sorted so the same
  map always gives the same bytes.
* A struct read from an array that is too short gives the fields at its end their
  `#[default]` (or the struct's own `Default` when it is `#[default]`, or `None`), so a struct
  can grow fields at its end and still read what was written before. Elements past its
  fields and keys of a map it has no field for are skipped.
* `#[msgpack(rename = "..")]` and `#[msgpack(rename_all = "..")]` name variants, and fields in
  maps. `#[msgpack(skip)]` is neither written nor read. `#[msgpack(skip_empty)]` leaves a
  field out when it is empty (`None`, nothing in it, zero, `false`, or a struct of such
  fields), as `skip_serializing_if` does; in an array that drops the element, so it belongs
  on fields at the end. `#[msgpack(transparent)]` writes a struct of one field as that
  field, as a `serde` newtype is written.
* `msgpack::Value` holds any MessagePack (`msgpack::parse(bytes)`, `value.get("key")`,
  `value.at(0)`, `to_bytes()`), and prints in a form close to JSON for looking at a file. A
  `msgpack::Reader` reads values one at a time (`head`, `skip`, `value`), and
  `msgpack::read_from(&mut reader, info)` reads the next one as a type, for several values
  one after another; the `write_*` functions write them by hand.
