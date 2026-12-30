# Reflection

This chapter covers reflection: how a program reads the description of a type while it
runs, and how it reads, changes and builds values through those descriptions. The data
formats built on reflection, such as JSON and TOML, have their own chapter,
[Data formats](data-formats.md).

To make a type describable, mark it `#[reflect]`. Then `type_info::<T>()` returns its
description, a `&reflect::TypeInfo` that the compiler wrote as read-only data. Nothing is
built when the program runs, and a type that no code asks about costs nothing.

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

| `TypeInfo` field | Meaning |
|---|---|
| `name`, `path` | The type's name, such as `Vec<Player>`, and the same name with the packages of its types, such as `Vec<game::Player>`. Types of the root package and of `core` have no package in `path`. `type_name::<T>()` returns `path` for any type. |
| `id` | A number computed from the packages and names in the type. It is the same in every build and different for every type. `type_id::<T>()` returns it for any type. |
| `kind` | One of `Bool`, `Int`, `Uint`, `Float`, `Char`, `Str`, `Unit`, `Struct`, `Tuple`, `Enum`, `Option`, `String`, `List` (a `Vec`, `Deque`, `Set`, `SortedSet` or `Heap`), `Map` (a `Map` or `SortedMap`), `Box`, `Arc`, `Array`, `Slice`, `Ref`, `Pointer` and `Opaque` (a function or a closure). |
| `size`, `align` | The values that `size_of` and `align_of` return. |
| `fields` | The fields of a struct or a tuple, each with `name`, `ty`, `offset`, `is_pub`, `doc` and `attrs`. The fields of a tuple are named `_0`, `_1` and so on. |
| `variants` | The variants of an enum, each with `name`, `value` (the number the variant casts to), `kind` (`Unit`, `Tuple` or `Record`), `fields`, `doc` and `attrs`. A value of the enum starts with a `u32` that holds the position of its variant. |
| `args` | The types this type is built from: the element type of a list, an array, a slice, a `Box` or a reference, the key and value types of a map, and the type arguments of a generic struct or enum. |
| `len` | The length of an array. |
| `doc` | The `///` comment above the type. |
| `attrs` | The attributes written on the type, except the compiler's own. `attr(name)` finds one by name. |

Rules for descriptions:

* Every type has exactly one description, so `a.is(b)` (or `a == b`) returns whether two
  descriptions belong to the same type.
* Numbers, `bool`, `char`, `str`, `()`, references, slices, arrays, tuples, `String`,
  `Option`, `Result`, `Box`, `Arc` and the collections `Vec`, `Deque`, `Set`, `SortedSet`,
  `Heap`, `Map` and `SortedMap` can be described whenever the types they contain can be.
  `Cell` and the locks cannot be described. `core` does not provide `Rc`.
* A field or enum variant marked `#[reflect(skip)]` is exempt from the reflectability and
  `#[default]` requirements. The field is omitted from `TypeInfo.fields`. The variant stays
  in `TypeInfo.variants` with empty `fields` so discriminant indices do not shift.
* Raw pointers, functions and closures can always be described, but only by name, kind and
  size. Their descriptions do not include the type a pointer points to or what a closure
  captured.
* A struct or an enum must be marked `#[reflect]`, and so must every struct and enum used
  in its fields. A field whose type is not `#[reflect]` is a compile error, reported where
  the `#[reflect]` type is declared. Private fields are described like public ones.
* The descriptions of collections cover their contents, not their internal fields (see
  [*Collections and boxes*](#collections-and-boxes)).
* In generic code, `type_info::<T>()` works for a bare type parameter `T`. The compiler
  checks whether `T` can be described when the function is used with a concrete type, as it
  does for `.clone()`.

## Custom attributes

A `#[reflect]` type, its fields and its variants can carry attributes that the compiler
gives no meaning to. They take three forms: `#[name]`, `#[name("text")]` and
`#[name(key = "text", flag, limit = 3)]`.

* `info.attr("name")` or `field.attr("name")` returns the attribute with that name, and
  `attr.get("key")` returns one of its values as text.
* A bare literal, as in `#[name("text")]`, has the key `""`.
* An attribute cannot use the name of one of the compiler's own attributes.

`core::cli` reads its arguments from attributes this way, and the data formats read
`#[default]` and their own attributes such as `#[json(rename = "title")]`.

## Values through their descriptions

`core::reflect` reads, changes and builds values of any described type. Serializers and
inspectors are written with it.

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

| Type | What it is for, and its methods |
|---|---|
| `Ref` | Reading a value. `reflect::of(&value)` returns a `Ref`, which holds a reference to the value and its description. `info` and `kind` describe the value. `as_i64`, `as_u64`, `as_f64`, `as_bool`, `as_char`, `as_str` (for a `str` or a `String`) and `as_address` (for a raw pointer) read a scalar. `fields`, `field(name)` and `field_at(i)` reach the fields, `variant` returns the variant an enum holds, and `some` returns the value inside an `Option`. `len`, `at(i)` and `elements()` read a list, an array or a slice, `entries` and `get(key)` read a map, and `deref` follows a reference or a `Box`. `downcast::<T>()` returns the value as a `&T`, and `to_value` returns a copy. `{}` prints the value. |
| `Mut` | Changing a value in place. `reflect::of_mut(&mut value)` returns a `Mut`. It has `field`, `field_at`, `at`, `some`, `get` and `downcast::<T>()` as `Ref` does, and `set_i64`, `set_u64`, `set_f64`, `set_bool`, `set_char`, `set_str` (for a `String`), `set(value)`, `push(value)` (for a list) and `insert(key, value)` (for a map). |
| `Value` | Owning a value of any described type, in its own heap allocation. `Value::of(x)` wraps a value, and `take::<T>()` unwraps it (it returns the `Value` itself as the `Err` when `T` is not its type). `from_i64(info, n)`, `from_u64`, `from_f64`, `from_bool`, `from_char`, `from_str` (which makes a `String`), `unit`, `list(info)`, `map(info)`, `none(info)`, `some(info, inner)` and `boxed(info, inner)` make values from their parts. `default_of(info)` returns the value of the type's `Default`, and `info.has_default()` returns whether the type implements `Default`. `as_ref` and `as_mut` return a `Ref` and a `Mut`. |
| `Builder` | Putting a struct, a tuple, an array or an enum variant together from its parts. Start with `Builder::new(info)` or `Builder::variant(info, "Name")`, call `set(i, value)` or `set_named(name, value)` in any order, then call `finish()`. |

* Every operation that can fail returns a `Result` whose error is a `reflect::Error`, and
  `message()` describes the failure. A number that does not fit its type, a value of
  another type and a field left without a value are all refused, and nothing is changed.
* A `Value` or a `Builder` that is dropped destroys the value it holds, dropping each part
  once.
* A `Ref` or a `Mut` behaves like a reference. It is valid only while the value it was made
  from is alive and has not moved.
* A `str`, a slice and a reference can be read but not built from parts, because they
  borrow from another value. Pass them whole, as in `Value::of("text")`.

### Collections and boxes

`Vec`, `Deque`, `Set`, `SortedSet` and `Heap` all have the kind `List`, and `args[0]` is the
type of their elements. `len()`, `at(i)` and `elements()` read a list. `Value::list(info)`
and `push` build one, and the collection puts each element in its place. The elements are
listed in this order:

| Collection | Order of its elements |
|---|---|
| `Vec` | By index. |
| `Deque` | From front to back. |
| `Set`, `SortedSet` | By value, so equal sets are always equal lists. |
| `Heap` | From the greatest. |

`Map` and `SortedMap` have the kind `Map`.

A `Box<T>` has the kind `Box` and an `Arc<T>` has the kind `Arc`. For both, `args[0]` is
`T`, `deref()` returns the value inside, and `Value::boxed(info, inner)` or
`Value::arc(info, inner)` constructs one. So a type can contain itself through a box, as in
`left: Option<Box<Tree>>`, and still be described. A `Box<dyn Trait>` cannot be a field of a
`#[reflect]` type, because the type of its value is known only when the program runs.

The formats built on reflection write a list as their array, a map as their map, and a box
or `Arc` as the value inside it.

## Data formats

`core::json`, `core::ron`, `core::toml`, `core::csv` and `core::msgpack` read and write
`#[reflect]` types through their descriptions, so a type needs no extra code to be saved or
loaded. They share attributes such as `#[default]` and `rename`. The
[Data formats](data-formats.md) chapter describes each format and the attributes it
understands.
