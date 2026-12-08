# Generics and traits

## Generics

Functions, structs, enums and impls can be generic. Instances are monomorphised.

```ebe
fn first<T>(items: &Vec<T>) -> Option<&T> { items.get(0) }
```

Type arguments are inferred or given with a turbofish: `Vec::<i32>::new()`,
`size_of::<T>()`.

Inside generic code a value of type `T` supports the operations every type has: moving it,
borrowing it, `==` and `!=`, `<` `<=` `>` `>=`, `.clone()`, `hash_of(&value, state)`,
formatting with `{}`, and `size_of`/`align_of`. `needs_drop::<T>()` (whether dropping a `T`
runs any code) and `is_copy::<T>()` (whether `T` is `#[copy]`) answer once the type is known,
so a generic body can skip work: `core::Vec` does not walk its elements to clear a
`Vec<f32>`, and copies a slice of a copy type in one go. `type_id::<T>()` is a `u64` naming
the type, the same in every build and different for every type (it is the `id` of the type's
description when it is `#[reflect]`), so a table can hold values of many types keyed by their
type; `type_name::<T>()` is the type's text with its packages, as `Vec<shapes::Circle>`.
Anything more has to be asked for with a
**bound**: `T: Shape` says that `T` implements the trait `Shape`, and gives a `T` the methods
of that trait (see *Traits*).

```ebe
fn total<T: Shape>(items: &Vec<T>) -> f64 {
    let mut sum = 0.0;
    for item in &items { sum += item.area(); }
    sum
}

fn pair<A, B>(a: &A, b: &B) -> String where A: Shape + Named, B: Named {
    format("{} {} {}", a.name(), a.area(), b.name())
}
```

* A generic function is checked once, where it is written, against its bounds: a method
  call or arithmetic on a `T` that no bound allows is an error there, not where the
  function is used.
* Where the function is used, the type arguments have to meet the bounds:
  `total(&numbers)` with a `Vec<i32>` is an error unless `i32` implements `Shape`.
* Bounds are written after the parameter, `<T: Shape + Named>`, or in a `where` clause
  before the body. Functions, methods and impls can have them; a struct or an enum cannot
  ask anything of its type parameters.

## Traits

A trait names a set of methods. A type has them where an `impl` of the trait for that type
says how:

```ebe
trait Shape {
    fn area(&self) -> f64;
    fn unit() -> Self;
}

struct Circle { r: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
    fn unit() -> Circle { Circle { r: 1.0 } }
}

impl Shape for f64 {
    fn area(&self) -> f64 { *self }
    fn unit() -> f64 { 1.0 }
}

fn main() {
    let c = Circle::unit();
    let side = 2.5;
    println("{} {}", c.area(), side.area());       // 3.0 2.5
    println("{}", Shape::area(&c));                // 3.0
}
```

* An impl gives every method the trait declares without a body, each with the signature
  the trait declares. `Self` is the type the impl is for. The methods are as visible as
  the trait: they are written without `pub`.
* Any package can implement any trait for a struct, an enum, a built-in type such as `i32`
  or `str`, or a view `[T]`, also for a generic type as a whole: `impl<T> Shape for Vec<T>`.
  This is how a type of another package gets new methods.
* Two impls of one trait that would both apply to some type are an error, wherever in the
  program they are written: `impl<T> Shape for Vec<T>` leaves no room for
  `impl Shape for Vec<i32>`.
* `value.method()` finds the method of a trait only where the trait is **in scope**: in the
  package that declares it, and in a file that imports it with `use`. What the type has of
  its own comes first. When two traits in scope give a type a method of the same name, say
  which one is meant: `Shape::area(&c)`.
* A function of a trait that takes no `self` is called through the type, `Circle::unit()`,
  or through the trait where the type shows: `let c: Circle = Shape::unit();`.
* Code sees the impls written in its own project or dependency and in what that depends
  on. A dependency does not see the impls of the project that uses it; its generic
  functions still work with the project's types, which meet the bounds where the project
  calls them.

### Bounds, bodies and supertraits

```ebe
trait Named {
    fn name(&self) -> str;
}

trait Shape: Named {                                     // every Shape is Named
    fn area(&self) -> f64;
    fn describe(&self) -> String {                       // a body: impls may leave it out
        format("{} of {}", self.name(), self.area())
    }
}

impl<T: Shape> Shape for Vec<T> {                        // an impl with a bound
    fn area(&self) -> f64 {
        let mut sum = 0.0;
        for item in &self { sum += item.area(); }
        sum
    }
}

fn largest<T: Shape>(a: T, b: T) -> T {
    if a.area() > b.area() { a } else { b }
}
```

* A type parameter with a bound has the methods of the bound's trait, whether or not the
  trait is imported: `item.area()`. A function of the trait without `self` is called as
  `T::unit()`. When two bounds give a method of the same name, say which trait:
  `Shape::area(&item)`.
* A method the trait gives a **body** is one every implementing type has. The body is
  written for any `Self` that implements the trait, so it can call the trait's other
  methods. An impl can replace it by writing the method itself.
* `trait Shape: Named` makes `Named` a **supertrait**: a type has to implement `Named` to
  implement `Shape`, and a `T: Shape` has the methods of both.
* `impl<T: Shape> Shape for Vec<T>` is an impl for every `Vec` whose elements are shapes.
  The bounds of an impl are not looked at when impls are checked for conflicts: there can
  be no second impl of `Shape` for a `Vec`.
* Generic code is still compiled once for each set of types it is used with. A call of a
  trait's method on a `T` becomes a direct call of the method of the type in question.

### Type parameters and associated types

A trait can take type parameters. A type then implements it once for each set of
arguments, and the arguments of a call say which impl is meant:

```ebe
trait Scale<By> {
    fn scale(self, by: By) -> Self;
}

impl Scale<f64> for Vec2 { fn scale(self, by: f64) -> Vec2 { .. } }
impl Scale<Vec2> for Vec2 { fn scale(self, by: Vec2) -> Vec2 { .. } }

v.scale(2.0);                          // Scale<f64>
v.scale(Vec2 { x: 1.0, y: 0.5 });      // Scale<Vec2>

fn twice<T: Scale<f64>>(value: T) -> T { value.scale(2.0) }
```

An **associated type** is a type each impl names: there is one per impl, so it follows
from the type the trait is implemented for.

```ebe
trait Iter {
    type Item;
    fn next(&mut self) -> Option<Item>;
}

struct Counter { at: i32, end: i32 }

impl Iter for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.at >= self.end { return None; }
        self.at += 1;
        Some(self.at)
    }
}

fn first<I: Iter>(mut it: I) -> Option<I::Item> { it.next() }

fn sum<I: Iter<Item = i32>>(mut it: I) -> i32 {
    let mut total = 0;
    while let Some(n) = it.next() { total += n; }
    total
}
```

* Inside the trait and its impls an associated type is named as it is, `Item`, or as
  `Self::Item`. Elsewhere it is named through a type parameter that the trait bounds:
  `I::Item`. For a type that is known, `I::Item` is simply the type its impl gives.
* A bound can say what an associated type has to be, `I: Iter<Item = i32>`, or leave it
  open and name it with a type parameter that is then worked out from the argument:
  `fn collect<I, T>(it: I) -> Vec<T> where I: Iter<Item = T>`.
* A `where` clause can bound an associated type: `where I: Iter, I::Item: Shape`.
* An impl gives every associated type of the trait once, with `type Name = ..;`, and can
  build it from its own type parameters: `type Item = (I::Item, I::Item);`.
* A trait with type parameters has its associated types per impl:
  `trait Add<Rhs> { type Output; .. }` lets `Meters + Meters` and `Meters + f64` give
  different types.

Not possible yet: a struct or an enum cannot name `T::Item` in a field (give it another type
parameter instead, as in `struct Map<I, A, B> { inner: I, f: |A| -> B }`), a trait cannot
bound its own associated types or type parameters, and `T::Item` is an error when two bounds
on `T` both declare an `Item`.

### The traits the language knows

The operations every type has are the methods of traits in `core`, which are in scope
everywhere. The compiler derives each of them for a type that has no impl. An impl
replaces what is derived: for the operator, in generic code, and for every value that
holds one of the type.

| Trait | Method | Used for |
|---|---|---|
| `Eq` | `fn eq(&self, other: &Self) -> bool` | `==` and `!=` |
| `Ord` | `fn cmp(&self, other: &Self) -> Ordering` | `<` `<=` `>` `>=`, `Vec::sort`: `Less` when `self` comes first, `Equal` when neither does, `Greater` when `other` does |
| `Hash` | `fn hash(&self, state: u64) -> u64` | `hash_of`, the keys of a `Map` |
| `Fmt` | `fn fmt(&self, out: &mut String)` | `{}` |
| `Clone` | `fn clone(&self) -> Self` | `.clone()` |

```ebe
struct Name { text: String }

impl Eq for Name {
    fn eq(&self, other: &Name) -> bool { self.text.to_lower() == other.text.to_lower() }
}
impl Hash for Name {
    fn hash(&self, state: u64) -> u64 { hash_of(&self.text.to_lower(), state) }
}
impl Fmt for Name {
    fn fmt(&self, out: &mut String) { format_into(out, "<{}>", self.text); }
}
```

* Without an impl the methods are there all the same: `a.cmp(&b)` gives the order of any
  two values, and `T: Ord` is a bound every type meets, which lets generic code call it.
* Equal values have to hash alike. Hashing a type that implements `Eq` and not `Hash` is an
  error, also as the key of a `Map`.
* `T: Clone` holds for every type that can be cloned. A type with a destructor can only be
  cloned by an impl of its own. Such an impl is taken to clone the values of the type's
  type arguments, except those it declares `?Sized`: `impl<T: ?Sized> Clone for Arc<T>`
  cannot be copying a value that may have no size, so an `Arc` of anything can be cloned.

Four more traits say what the language can do with a type:

| Trait | Method | Gives the type |
|---|---|---|
| `Drop` | `fn drop(&mut self)` | A destructor (see [*Cleanup*](ownership.md#cleanup-drop-and-defer)). |
| `AsStr` | `fn as_str(&self) -> str` | The methods of `str`, and slicing as one. |
| `AsSlice` | `type Item; fn as_slice(&self) -> [Item]` | Indexing, slicing, `for` loops, and the methods of `[T]`. |
| `AsMutSlice` | `type Item; fn as_mut_slice(&mut self) -> [mut Item]` | The methods of `[mut T]`, such as `sort`, on a mutable value. |

An impl of any of these nine traits changes what the language itself does with a type, so
it is written where the type is declared, for the type as a whole and without bounds:
`impl<T> Fmt for Pair<T>`, not `impl Fmt for Pair<i32>`.

`Send` and `Sync`, which say what may cross between threads, are described under [*Threads*](threads.md).

### Operators

Arithmetic on numbers is built into the language. On any other type an operator is a method
of a trait in `core`, also in scope everywhere:

| Operator | Trait | Method |
|---|---|---|
| `a + b`, `a - b`, `a * b`, `a / b`, `a % b` | `Add<Rhs>`, `Sub<Rhs>`, `Mul<Rhs>`, `Div<Rhs>`, `Rem<Rhs>` | `fn add(self, rhs: Rhs) -> Output` and so on |
| `-a` | `Neg` | `fn neg(self) -> Output` |
| `a[i]` | `Index<Idx>` | `fn index(&self, index: Idx) -> &Output` |
| `a[i] = x`, `&mut a[i]` | `IndexMut<Idx>` | `fn index_mut(&mut self, index: Idx) -> &mut Output` |

```ebe
#[copy]
struct Vec2 { x: f64, y: f64 }

impl Add<Vec2> for Vec2 {
    type Output = Vec2;
    fn add(self, rhs: Vec2) -> Vec2 { Vec2 { x: self.x + rhs.x, y: self.y + rhs.y } }
}
impl Mul<f64> for Vec2 {
    type Output = Vec2;
    fn mul(self, rhs: f64) -> Vec2 { Vec2 { x: self.x * rhs, y: self.y * rhs } }
}

let moved = position + velocity * 0.5;

fn sum<T: Add<T, Output = T>>(a: T, b: T) -> T { a + b }
```

* `Rhs` is the type of the right operand and `Output` the type of the result, so
  `Vec2 * f64` and `Vec2 * Vec2` can both exist and give different types.
* A number type can be the left operand too: with `impl Mul<Vec2> for f64`, `2.0 * v`
  works. A literal on the left takes the type whose impl takes the right operand, `f32`
  before `f64` for a float literal.
* An operator takes its operands: `a + b` moves an `a` that is not copy.
* `a += b` on such a type is `a = a + b`, so `Add` has to give back the type of `a`. The same
  goes for `-=`, `*=`, `/=` and `%=`.
* The number types implement these traits with the built-in operators, which is what lets
  `sum` above work for `i32` and `f64`. A bound is what gives a type parameter an operator:
  `a + b` on a bare `T` is an error.
* `a[i]` goes through `Index` only for a type that does not implement `AsSlice`. Writing to
  the element, or borrowing it with `&mut`, calls `index_mut` of `IndexMut`.
* The comparison operators are `Eq` and `Ord` (see above). The bit operators and shifts are
  for integers and `bool` only.

### Iterators

An iterator hands out a sequence one item at a time. It is any type that implements the
trait `Iterator` of `core`, which asks for one method and gives the rest:

```ebe
struct Countdown { from: i32 }

impl Iterator for Countdown {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.from == 0 { return None; }
        self.from -= 1;
        Some(self.from + 1)
    }
}

let countdown = Countdown { from: 3 };
for n in countdown.filter(|n| *n != 2) { println("{}", n); }    // 3 1

let total = items.iter().filter(|item| item.price > limit).map(|item| item.price).fold(0, |a, b| a + b);
let names: Vec<str> = items.iter().map(|item| item.name).collect();
```

| Method | |
|---|---|
| `map(f)`, `filter(keep)`, `enumerate()` | Another iterator: over what `f` makes of each item, over the items `keep` says yes to, over each item with its position. |
| `fold(start, f)`, `each(f)`, `collect()`, `count()` | Run the iterator to its end: combine the items, call `f` with each, gather them into a collection, count them. |
| `filter_map(f)`, `map_while(f)`, `flatten()`, `skip_while(test)`, `scan(state, f)`, `inspect(f)`, `cycle()` | Another iterator: over the `Some`s that `f` makes, over them until the first `None`, over the items of iterators that are themselves the items, over the items after the first one `test` says no to, over what `f` makes with a state it changes as it goes (stopping at `None`), over the items while `f` looks at each, over the items again and again. |
| `partition(test)`, `product()`, `core::unzip(pairs)` | Run it to its end: two `Vec`s of the items `test` says yes and no to, the items multiplied (starting from one), two `Vec`s of the halves of pairs. |
| `find(test)`, `position(test)`, `any(test)`, `all(test)` | Run it as far as needed. |
| `zip(other)`, `chain(other)`, `flat_map(f)` | Another iterator: over pairs of an item of each, over the items of one and then the other, over the items of the iterators `f` makes of each item. |
| `take(n)`, `skip(n)`, `step_by(n)`, `take_while(test)`, `peekable()` | Another iterator over part of the items; a `Peekable` has `peek()`. |
| `last()`, `nth(n)`, `min()`, `max()`, `min_by_key(key)`, `max_by_key(key)`, `min_by(before)`, `max_by(before)` | One item, or `None` when there is none. `min` and `max` compare with `<`. |
| `sum()`, `sum_from(start)` | Add the items up with `+`. `sum` starts from zero, so its items are numbers. |

`collect` gathers the items into any type that implements `FromIterator`: a `Vec`, a `Set`,
a `Map` of pairs, a `Deque`, a `Heap`, or a `String` of `char`s or `str`s. The type is
said by the variable, by a turbofish, or by where the result goes:

```ebe
let names: Vec<str> = items.iter().map(|item| item.name).collect();
let unique = words.iter().map(|w| *w).collect::<Set<_>>();
let by_name: Map<str, i32> = items.iter().map(|item| (item.name, item.price)).collect();
let text: String = chars.iter().map(|c| c.to_upper()).collect();
```

A range is a value too: `0..n` and `a..=b` outside a `for` header and an index are a
`core::Range` and a `core::RangeInclusive`, iterators over integers.

```ebe
let squares: Vec<i32> = (1..=4).map(|x| x * x).collect();   // [1, 4, 9, 16]
let cells = (0..h).flat_map(|y| (0..w).map(|x| (x, y))).collect::<Vec<_>>();
for i in (0..10).rev().step_by(3) { .. }                  // 9 6 3 0
let total = (1..=100).sum();
```

* An iterator does nothing until it is asked. `map` and `filter` only wrap it; a chain makes
  no list in between, and stops as soon as `find`, `any` or a `break` has what it needs.
* `for item in it` takes the iterator and drops it when the loop is left. `for item in &mut it`
  advances it where it is, so it can be used again afterwards.
* `Vec` has `iter()` for its elements by reference, `iter_mut()` to change them in place and
  `into_iter()`, which gives the vector up for its elements by value. `Map` has `iter()`
  for pairs of a key and a value, both by reference.
* `filter` and `find` are given a reference to the item, since the item is kept: over
  `v.iter()`, whose items are references already, that is a reference to a reference.
* An iterator over references is only good while what it refers to stays where it is, like
  the references themselves.

### Trait objects

Generic code is compiled once for each type it is used with. A **trait object** is the other
way to write code for many types: `dyn Shape` is the type of *some* value that implements
`Shape`, whichever it is when the program runs. Such a value has no size of its own, so it
is always behind a pointer: `&dyn Shape` and `&mut dyn Shape` borrow one, `Box<dyn Shape>`
owns one.

```ebe
fn describe(shape: &dyn Shape) -> String {
    format("{} with area {}", shape.name(), shape.area())
}

let circle = Circle { r: 1.0 };
let square = Square { side: 2.0 };
describe(&circle);                                 // a `&Circle` where a `&dyn Shape` is expected
let mut shapes: Vec<&dyn Shape> = Vec::new();      // values of different types in one list
shapes.push(&circle);
shapes.push(&square);
for shape in &shapes { println("{}", shape.area()); }

let mut owned: Vec<Box<dyn Shape>> = Vec::new();   // the list owns its shapes
owned.push(Box::new(Circle { r: 3.0 }));
owned.push(Box::new(Square { side: 1.0 }));
```

* A reference to a value becomes a reference to a `dyn` value wherever one is expected: as
  an argument, in a `let` with a type, as a result, as a field. The reference then carries
  the table of its type's methods with it, and is two words. A `Box<Circle>` becomes a
  `Box<dyn Shape>` the same way.
* A method call on a `dyn` value looks its code up in that table. The value has the
  methods of the trait and of its supertraits that take `&self` or `&mut self`, have no
  type parameters of their own and do not speak of `Self` otherwise. A trait whose impls
  have to give a method that is not of that kind cannot be used as a `dyn` type; a method
  with a body that is not of that kind is just not there for a `dyn` value.
* `dyn Iterator<Item = i32>` says what the associated types of the trait are: every one of
  them has to be given.
* A `dyn` value prints with `{}` as the value it is. It cannot be compared, hashed or
  cloned, and neither can a value that holds one: nothing can be derived for a type that
  is only known when the program runs.
* Two branches do not meet in a `dyn` type by themselves: write
  `let shape: &dyn Shape = if round { &circle } else { &square };` with the type, since
  `if round { &circle } else { &square }` alone is an `if` with two types.
* A reference to a `dyn` value is good for as long as the value is, like every reference.

### `Box`

`Box<T>` is a value kept on the heap that the box owns: dropping the box drops the value and
gives its memory back. It is one pointer wide whatever it holds.

```ebe
enum List { End, Node(i32, Box<List>) }            // a type that holds a value of its own kind

let mut point = Box::new(Point { x: 1, y: 2 });
point.x = 5;                                       // fields and methods of what it holds
println("{} {}", point.sum(), *point);
let back: Point = point.into_inner();              // out of the box again
```

* `Box::new(value)` moves a value to the heap and `into_inner()` takes it back out. The
  methods and fields of what a box holds are reached through the box, after the box's own;
  `*b` is the value itself, and `as_ref()` and `as_mut()` give references to it.
* A box compares, orders, hashes, prints and clones as what it holds.
* `Box<dyn Shape>` owns a value of a type that is only known when the program runs, and
  drops it as that type. It is how a function gives back "some shape", and how a `Vec`
  owns values of different types.
* A box of an iterator is an iterator, so a function can give back some iterator without
  naming its type:

  ```ebe
  fn evens(limit: i32) -> Box<dyn Iterator<Item = i32>> {
      Box::new(numbers(limit).filter(|n| *n % 2 == 0))
  }
  ```

A type parameter stands for a type with a size of its own. `T: ?Sized` lifts that, so that a
`dyn` type can take its place: `struct Box<T: ?Sized>`, `fn show<T: ?Sized + Shape>(shape: &T)`.
Such a `T` can only be used behind a pointer.

What a box holds is changed through a box that can itself be changed: a `mut` variable or a
`&mut Box<T>`, not a `&Box<T>`.

### `Deref`: a value that stands for another

`Box` reaches what it holds through two traits in `core`, which any type can implement:

```ebe
pub trait Deref {
    type Target: ?Sized;
    fn deref(&self) -> &Self::Target;
}

pub trait DerefMut: Deref {
    fn deref_mut(&mut self) -> &mut Self::Target;
}
```

```ebe
struct Checked { value: Config, reads: u32 }

impl Deref for Checked {
    type Target = Config;
    fn deref(&self) -> &Config { &self.value }
}

let c = Checked { value: load(), reads: 0 };
println("{} {}", c.port, c.describe());            // a field and a method of the `Config`
let config: &Config = &*c;
```

* `*c` is the value `deref` gives a reference to. A method or a field that `c` does not have
  itself is looked for there, and behind that value in turn (a `Box<Box<T>>` gives a `T`).
  The type's own methods, those of the traits it implements, and its own fields that can be
  named come first.
* Writing to `*c`, to one of its fields, or calling a `&mut self` method through `c` uses
  `deref_mut`. A type that implements only `Deref` gives its value to read and not to change.
* `type Target: ?Sized;` says the type may be a `dyn` type: `type Target = dyn Shape;`. That
  is the one thing a trait can say of an associated type, and without it an associated type
  has a size of its own.
* Indexing and slicing look behind the value as well when its type has no elements of its
  own: a `Box<Vec<i32>>` is indexed as the `Vec`.
* Generic code asks with a bound: `fn port<P: Deref<Target = Config>>(p: &P) -> u16 { p.port }`.
* A struct that is nothing but one pointer to its one `?Sized` type parameter, as
  `struct Own<T: ?Sized> { ptr: *T }`, becomes an `Own<dyn Shape>` from an `Own<Circle>`
  wherever one is expected, as a `Box` does.
