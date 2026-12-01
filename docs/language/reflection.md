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
| `name`, `path` | `Vec<Player>`, and the same with packages: `Vec<game::Player>`. |
| `id` | A number made from `path`, the same in every build. |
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
| `Value` | A value of any described type in a box of its own. `Value::of(x)`, `take::<T>()` (the box comes back as the `Err` when `T` is not its type), `from_i64(info, n)`, `from_u64`, `from_f64`, `from_bool`, `from_char`, `from_str` (a `String`), `unit`, `list(info)`, `map(info)`, `none(info)`, `some(info, inner)`, `as_ref`, `as_mut`. |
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
