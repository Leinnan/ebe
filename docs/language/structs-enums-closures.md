# Structs, enums, tuples and closures

## Structs, enums and `match`

```ebe
#[copy]
struct Point { x: f64, y: f64 }

enum Shape {
    Circle(f64),
    Rect { w: f64, h: f64 },
    Empty,
}

impl Shape {
    pub fn area(&self) -> f64 {
        match self {
            Shape::Circle(r) => 3.14159 * *r * *r,
            Shape::Rect { w, h } => *w * *h,
            Shape::Empty => 0.0,
        }
    }
}
```

* A struct without fields can be declared as `struct Marker;`. Its name is then also its
  value and a pattern: `let m = Marker;`.
* The attributes are `#[copy]` and `#[reflect]` on structs and enums, `#[test]` and
  `#[track_caller]` on functions (see [*Tests*](tests-and-docs.md#tests), and [*Equality, ordering, hashing,
  formatting*](equality-and-formatting.md)), `#[thread_local]` on statics, `#[link(name = "..")]` on `extern` blocks,
  `#[link_name("..")]` on extern functions, `#[export]` on functions C calls by name, and
  `#[cfg(..)]` on any item (see [*Calling C*](calling-c.md)).
  Any other attribute on an item is an error.
  The fields and variants of a `#[reflect]` type can carry attributes of your own (see
  [*Reflection*](reflection.md)).
* Methods live in `impl` blocks and take `self`, `&self` or `&mut self`. Functions without
  `self` are called as `Type::name(..)`. An `impl` must be in the same package as its type;
  a type of another package gets methods from a trait (see [*Traits*](generics-and-traits.md#traits)).
* `match` must be exhaustive. Patterns: literals, bindings, `_`, enum variants, struct
  patterns (`Point { x, .. }`), ranges of integers or characters (`1..=9`, `'a'..'z'`) and
  alternatives (`'+' | '-'`, which cannot bind variables). `if let` and `while let` handle
  the single-pattern case.
* `let pattern = value else { .. };` binds the pattern's variables for the rest of the block
  when it matches, and runs the block when it does not; that block must not finish, so it
  ends in `return`, `break`, `continue` or a call such as `panic`:
  `let Some(player) = game.player() else { return };`.
* An arm can carry a guard: `Shape::Circle(r) if *r > 10.0 => ..`. The arm is taken only when
  the guard is true, so a guarded arm covers nothing for exhaustiveness, and it cannot move
  a value out of what is matched: match on a reference.
* The variants of an enum without fields can be numbered, `enum Key { Enter = 13, Space = 32,
  Next }`, each unnumbered one following the one before it. `key as i32` gives the number.
* Matching on a reference binds references (`r` above is `&f64`). Matching on an owned value
  moves the bound parts out of it.


An enum whose variants hold nothing is made from its number with `E::from_number(n)`, an
`Option` that is `None` for a number no variant has; `variant as i32` goes the other way.
An enum that defines its own `from_number` keeps it.

```ebe
enum Level { Low = 1, Mid = 5, High = 9 }
assert_eq(Level::from_number(5), Some(Level::Mid));
assert_eq(Level::from_number(6), None);
```

## Tuples

A tuple groups a few values without naming a struct for them:

```ebe
fn div_rem(a: i32, b: i32) -> (i32, i32) {
    (a / b, a % b)
}

let (quotient, remainder) = div_rem(17, 5);
let pair = div_rem(9, 2);
println("{} {} {}", pair.0, pair.1, pair);      // 4 1 (4, 1)
```

Elements are read and assigned with `.0`, `.1` and so on, and taken apart with a pattern in
`let`, `match` and `for`: `for (name, count) in &totals { .. }`. A tuple is copy when its
elements are, and compares, orders, hashes and prints like any other value. Tuples have two
to eight elements.

## Closures

A closure is a function written where it is used, which can use the variables around it:

```ebe
let limit = 20;
let pricey = items.iter().filter(|item| item.price > limit).count();
items.sort_by(|a, b| a.price.cmp(&b.price));

let add = |a: i32, b: i32| a + b;
let describe = |n: i32| -> str {
    if n < 0 { return "negative"; }
    "not negative"
};
```

* Parameter types can be left out when the closure is passed to a function or assigned to a
  variable whose type says what they are. A result type needs a block for the body. `return`
  and `?` inside a closure leave the closure.
* The type of a closure is written `|A, B| -> R`: `fn apply(f: |i32| -> i32, x: i32) -> i32`.
  A named function or an enum variant can be passed where a closure is expected:
  `numbers.iter().map(double)`, `result.map_err(AppError::Io)`. A plain function pointer `fn(A) -> R`
  is a different, thinner type, the one C understands.
* **A closure captures by value.** The variables it uses are copied into it, or moved into it
  when they are not copy, at the point where it is written; afterwards a moved variable can no
  longer be used outside. The closure owns what it captured and drops it when it is dropped
  itself. A closure can be called any number of times.
* Because the captured variables are the closure's own, assigning to one inside the closure
  changes the closure's copy and not the variable outside. To share a variable, capture a
  reference to it, which like every reference in Ebe is yours to keep valid:

  ```ebe
  let mut total = 0;
  let slot = &mut total;
  let add = |n: i32| { *slot += n; };
  add(5);
  ```
* A closure is moved, not copied, and cannot be cloned. It can be stored in a struct field
  or a `Vec` and returned from a function; a field holding one is called as
  `(button.on_click)(x)`. A closure captures at most eight variables, and a closure written
  inside another closure cannot take a non-copy variable from the function around both.
