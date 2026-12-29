# Generics and traits

This chapter covers how to write code that works for many types. It has six parts:

1. [Generics](#generics): functions and types with type parameters, and the bounds that
   state what a type parameter must support.
2. [Traits](#traits): sets of methods that types implement, with default bodies,
   supertraits, associated types, and the traits that the language itself uses.
3. [Operators](#operators): `+`, `*`, `[]` and the other operators on your own types.
4. [Iterators](#iterators): the `Iterator` trait, its methods, `collect` and ranges.
5. [Trait objects](#trait-objects): `dyn Trait`, for values whose type is known only when
   the program runs.
6. [`Box`](#box) and [`Deref`](#deref-a-value-that-stands-for-another): values on the heap,
   and types that stand for another value.

## Generics

Functions, structs, enums and impls can be generic: they take type parameters, written in
angle brackets.

```ebe
fn first<T>(items: &Vec<T>) -> Option<&T> { items.get(0) }
```

Generic code is monomorphized: the compiler builds a separate copy of it for each set of
type arguments that it is used with.

Type arguments are usually inferred. To give them explicitly, write `::<..>` after the
name, which is called the turbofish syntax: `Vec::<i32>::new()`, `size_of::<T>()`.

The type arguments of an enum go on the enum or on its variant, but not on both.
`Option::<i64>::Some(5)` and `Some::<i64>(5)` are the same, and so are `Option::<u8>::None`
and `None::<u8>`.

### What a type parameter can do

Inside generic code, a value of type `T` supports the operations that every type has:

* moving and borrowing it;
* `==` and `!=`, and `<`, `<=`, `>` and `>=`;
* `.clone()` and `hash_of(&value, state)`;
* formatting with `{}`;
* `size_of` and `align_of`.

These built-in functions return facts about `T` once the type is known:

| Function | Returns |
|---|---|
| `needs_drop::<T>()` | Whether dropping a `T` runs any code. |
| `is_copy::<T>()` | Whether `T` is a copy type (`#[copy]`). |
| `type_id::<T>()` | A `u64` that identifies the type. It is the same in every build and different for every type. When the type is `#[reflect]`, it is the `id` of the type's description. |
| `type_name::<T>()` | The type's name with its packages, such as `Vec<shapes::Circle>`. |

A generic body can use them to skip work. `core::Vec` does not walk its elements to clear
a `Vec<f32>`, and it copies a slice of a copy type in one step. A table can use
`type_id` as a key to hold values of many types.

Anything more requires a bound.

### Bounds

A **bound** states that a type parameter implements a trait. `T: Shape` states that `T`
implements the trait `Shape`, and gives a value of type `T` the methods of that trait (see
[*Traits*](#traits)).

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

* The compiler checks a generic function once, where it is written, against its bounds. A
  method call or arithmetic on a `T` that no bound allows is an error in the generic
  function, not where the function is used.
* Where the function is used, the type arguments must meet the bounds. `total(&numbers)`
  with a `Vec<i32>` is an error unless `i32` implements `Shape`.
* Bounds are written after the parameter, `<T: Shape + Named>`, or in a `where` clause
  before the body.
* Functions, methods and impls can have bounds. A struct or an enum cannot put bounds on
  its type parameters.

## Traits

A trait is a named set of methods. It can also declare [associated
types](#type-parameters-and-associated-types) and [constants](#constants-in-traits). A type
has those methods when an `impl` of the trait for that type provides them:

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

* An impl provides every method that the trait declares without a body, each with the
  signature that the trait declares. Inside the impl, `Self` is the type the impl is for.
* The methods of an impl are as visible as the trait, so they are written without `pub`.
* A package can implement any trait for a struct, an enum, a built-in type such as `i32`
  or `str`, or a slice `[T]`. An impl can also cover a generic type as a whole:
  `impl<T> Shape for Vec<T>`. This is how a type from another package gets new methods.
* The exceptions are the nine traits in
  [*The traits the language knows*](#the-traits-the-language-knows), and `Send` and `Sync`
  (see [*Threads*](threads.md#send-and-sync)). Their impls must be written in the package
  that declares the type.
* Two impls of one trait that could both apply to the same type are an error, wherever in
  the program they are written. `impl<T> Shape for Vec<T>` leaves no room for
  `impl Shape for Vec<i32>`.

### Calling trait methods

* A method call `value.method()` finds a trait's method only where the trait is **in
  scope**: in the package that declares the trait, and in a file that imports it with
  `use`.
* The type's own methods, from its `impl Type` blocks, take precedence over trait methods.
* When two traits in scope give a type methods with the same name, call the method through
  the trait to choose one: `Shape::area(&c)`.
* A trait function without `self` is called through the type, `Circle::unit()`. It can
  also be called through the trait when the type is known from the context:
  `let c: Circle = Shape::unit();`.
* A project or a dependency sees the impls written in itself and in the packages it
  depends on. A dependency does not see the impls of the project that uses it. Its generic
  functions still work with the project's types, because the bounds are checked where the
  project calls them.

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
  `T::unit()`. When two bounds provide a method with the same name, name the trait:
  `Shape::area(&item)`.
* A method that the trait gives a **body**, also called a default method, is a method that
  every implementing type has. The body is written for any `Self` that implements the
  trait, so it can call the trait's other methods. An impl can replace the body by writing
  the method itself.
* `trait Shape: Named` makes `Named` a **supertrait** of `Shape`. A type must implement
  `Named` to implement `Shape`, and a `T: Shape` has the methods of both traits.
* `impl<T: Shape> Shape for Vec<T>` is an impl for every `Vec` whose elements are shapes.
  The compiler ignores the bounds of an impl when it checks impls for conflicts, so there
  can be no second impl of `Shape` for any `Vec`.
* Generic code is still compiled once for each set of types that it is used with. A call
  of a trait method on a `T` becomes a direct call of the method of the actual type.

### Type parameters and associated types

A trait can take type parameters. A type then implements the trait once for each set of
type arguments, and the argument types of a call select the impl:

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

An **associated type** is a type that each impl of a trait names. There is one per impl,
so the type that implements the trait determines it.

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

* Inside the trait and its impls, an associated type is named `Item` or `Self::Item`.
  Elsewhere it is named through a type parameter with the trait as a bound: `I::Item`. For
  a known type, `I::Item` is the type that its impl names.
* A bound can fix an associated type, `I: Iter<Item = i32>`. It can also leave it open and
  name it with another type parameter, which the compiler infers from the argument:
  `fn collect<I, T>(it: I) -> Vec<T> where I: Iter<Item = T>`.
* A `where` clause can put a bound on an associated type: `where I: Iter, I::Item: Shape`.
* An impl names every associated type of the trait once, with `type Name = ..;`. It can
  build the type from its own type parameters: `type Item = (I::Item, I::Item);`.
* A trait with type parameters has separate associated types for each impl. With
  `trait Add<Rhs> { type Output; .. }`, `Meters + Meters` and `Meters + f64` can have
  different result types.

#### Inference from bounds

A bound that names an associated type, such as `I: Iterator<Item = T>`, takes part in type
inference. When `I` is known, the compiler finds `T`. When `T` is known and part of `I` is
not, the compiler finds that part. This holds for the bounds of functions and of impls,
including `where` clauses and supertraits.

```ebe
struct Window<I, T> { inner: I, prev: Option<T> }

impl<I: Iterator<Item = T>, T: Clone> Iterator for Window<I, T> {
    type Item = (T, T);
    fn next(&mut self) -> Option<(T, T)> {
        if self.prev.is_none() { self.prev = self.inner.next(); }
        let a = self.prev.take()?;
        let b = self.inner.next()?;
        self.prev = Some(b.clone());
        Some((a, b))
    }
}

// `T` is `u8`, and so is the literal in `prev`
let bytes: [u8; 2] = [2, 3];
let sums: Vec<u8> = Window { inner: bytes.iter().cloned(), prev: Some(1) }
    .map(|pair| pair.0 + pair.1)
    .collect();
```

The compiler uses only the one impl that is for the type. A type that nothing settles stands
for `()`, as in `None.is_none()`. When `()` does not meet a bound, the compiler reports that
it cannot infer the type, and names the field or the argument to give a type.

These are not possible yet:

* A struct or an enum cannot name `T::Item` in a field. Give it another type parameter
  instead, as in `struct Window<I, T> { inner: I, prev: Option<T> }`. A bound of the impl
  then [finds that parameter](#inference-from-bounds).
* An associated type is named only through a type parameter. There is no
  `<Type as Trait>::Item`, and no `Pairs<i32>::Item`. Write the type that the impl gives.
* A trait cannot put bounds on its own associated types or type parameters.
* `T::Item` is an error when two bounds on `T` both declare an `Item`.

### Constants in traits

A trait can declare constants. Each impl of the trait gives them their values. A constant
with a value in the trait has a **default**, which an impl can leave out.

```ebe
trait Vertex {
    const FLOATS: usize;
    const NAME: str = "vertex";
    const BYTES: usize = Self::FLOATS * 4;
}

struct Flat {}

impl Vertex for Flat {
    const FLOATS: usize = 2;
}

struct Lit {}

impl Vertex for Lit {
    const FLOATS: usize = 6;
    const NAME: str = "lit";
}

fn describe<V: Vertex>(count: usize) -> String {
    format("{}: {} vertices, {} bytes", V::NAME, count, count * V::BYTES)
}

const FLAT_QUAD: [u8; Flat::BYTES * 4] = [0; Flat::BYTES * 4];

fn main() {
    println("{}", describe::<Lit>(3));          // lit: 3 vertices, 72 bytes
    println("{}", describe::<Flat>(3));         // vertex: 3 vertices, 24 bytes
    println("{}", FLAT_QUAD.len());             // 32
}
```

* A constant of a trait can have any type that [a constant](basics.md#constants) can have.
  It can also have the type `Self` or an associated type.
* A default can read the other constants of the trait and of its supertraits, as
  `Self::FLOATS` does above.
* A constant is read as `Type::NAME`, `T::NAME` or `Self::NAME`. `T::NAME` needs a bound on
  `T` whose trait, or a supertrait of it, declares the constant.
* The trait must be in scope, as for a method. A constant in the inherent impl of the type
  comes first.
* When two traits declare a constant with one name, name the trait and give the type as a
  type argument: `Vertex::BYTES::<Flat>`. Ebe has no `<T as Trait>::` paths.
* For a known type, the constant is a compile-time constant. It can be an array length, the
  value of a `const` or a `static`, or a pattern. A default that calls a function or uses
  `size_of` is the exception for lengths and patterns. A `const` item that holds its value can
  be both.
* For a type parameter, the value is known when the generic function is compiled for a
  type. It can be read in a `const` block, but it cannot be an array length or a pattern.
* The value of a struct, enum, tuple or array constant cannot be a pattern.
* The constants of a trait have the visibility of the trait.
* A constant that depends on itself is an error.

Constants do not affect whether a trait can be a [`dyn` type](#trait-objects). A `dyn`
value has no constants, because its type is not known when the program is compiled. A
`T: Shape + ?Sized` can be such a type, so `T::NAME` is an error for it. To read a value
through a `dyn` value, add a method that returns the constant.

### The traits the language knows

The operations that every type has are the methods of traits in `core`. These traits are
in scope everywhere. The compiler derives an implementation of each one for every type
that has no impl of it. An impl that you write replaces the derived implementation in
every place: for the operator, in generic code, and for every value that contains a value
of the type.

| Trait | Method | Used for |
|---|---|---|
| `Eq` | `fn eq(&self, other: &Self) -> bool` | `==` and `!=` |
| `Ord` | `fn cmp(&self, other: &Self) -> Ordering` | `<` `<=` `>` `>=` and `Vec::sort`. Returns `Less` when `self` comes first, `Equal` when neither comes first, and `Greater` when `other` comes first. |
| `Hash` | `fn hash(&self, state: u64) -> u64` | `hash_of`, and the keys of a `Map` |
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

* Without an impl, the methods exist all the same. `a.cmp(&b)` returns the order of any
  two values, and `T: Ord` is a bound that every type meets, so generic code can call it.
* Equal values must have equal hashes. Hashing a type that implements `Eq` but not `Hash`
  is an error, also when the type is the key of a `Map`.
* `T: Clone` holds for every type that can be cloned. A type with a destructor can be
  cloned only through an impl of `Clone`.
* The compiler assumes that an impl of `Clone` for a generic type clones the values of
  the type's type arguments, so the type can be cloned only when they can. Type parameters
  that the impl declares `?Sized` are the exception. A value that may have no known size
  cannot be copied, so `impl<T: ?Sized> Clone for Arc<T>` makes another owner of the same
  value, and an `Arc` of any type can be cloned.

Four more traits give a type abilities that the language provides:

| Trait | Method | Gives the type |
|---|---|---|
| `Drop` | `fn drop(&mut self)` | A destructor (see [*Cleanup*](ownership.md#cleanup-drop-and-defer)). |
| `AsStr` | `fn as_str(&self) -> str` | The methods of `str`, and slicing like a `str`. |
| `AsSlice` | `type Item; fn as_slice(&self) -> [Item]` | Indexing, slicing, `for` loops, and the methods of `[T]`. |
| `AsMutSlice` | `type Item; fn as_mut_slice(&mut self) -> [mut Item]` | The methods of `[mut T]`, such as `sort`, on a mutable value. |

An impl of any of these nine traits changes what the language itself does with a type.
So the impl must be written in the package that declares the type, and for the type as a
whole: `impl<T> Fmt for Pair<T>`, not `impl Fmt for Pair<i32>`. A built-in type such as
`i32` cannot get an impl of these traits.

The type parameters of such an impl can have bounds: `impl<T: Eq> Eq for Pair<T>`. A value
whose type arguments do not meet the bounds cannot be used that way. If `Handle` is not
`Eq`, comparing two `Pair<Handle>` is an error at the comparison. When the comparison is in
generic code, the error lists the calls that lead to it from the program. An impl of `Drop` also cannot have bounds,
because every value of the type must be droppable.

`Send` and `Sync`, which control what may be passed between threads, are described in
[*Threads*](threads.md).

## Operators

Arithmetic on numbers is built into the language. On any other type, an operator calls a
method of a trait in `core`. These traits are also in scope everywhere:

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

* `Rhs` is the type of the right operand and `Output` is the type of the result. So
  `Vec2 * f64` and `Vec2 * Vec2` can both exist and have different result types.
* A number type can be the left operand too: with `impl Mul<Vec2> for f64`, `2.0 * v`
  works. A literal on the left takes the number type whose impl accepts the right operand.
  For a float literal, `f32` is tried before `f64`.
* An operator takes its operands by value: `a + b` moves `a` when `a` is not a copy type.
* On such a type, `a += b` means `a = a + b`, so the `Add` impl must return the type of
  `a`. The same applies to `-=`, `*=`, `/=` and `%=`.
* The number types implement these traits with the built-in operators, so `sum` above
  works for `i32` and `f64`. A type parameter gets an operator only from a bound: `a + b`
  on a `T` without a bound is an error.
* `a[i]` calls `Index` only for a type that does not implement `AsSlice`. Writing to the
  element, or borrowing it with `&mut`, calls `index_mut` of `IndexMut`.
* The comparison operators come from `Eq` and `Ord` (see
  [*The traits the language knows*](#the-traits-the-language-knows)). The bit operators
  and shifts work only on integers and `bool`.

## Iterators

An iterator yields a sequence of items, one at a time. It is any type that implements the
trait `Iterator` from `core`. The trait requires one method, `next`, and provides all the
others:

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

* An iterator does nothing until code asks it for items. `map` and `filter` only wrap
  it. A chain of methods builds no list in between, and it stops as soon as `find`, `any`
  or a `break` has what it needs.
* `for item in it` takes ownership of the iterator and drops it when the loop ends.
  `for item in &mut it` advances the iterator in place, so it can be used again
  afterwards.
* `Vec` has `iter()` for its elements by reference, `iter_mut()` to change them in place,
  and `into_iter()`, which consumes the vector and yields its elements by value. `Map` has
  `iter()`, which yields pairs of a key and a value, both by reference.
* `filter` and `find` receive a reference to the item, because the iterator keeps the
  item. Over `v.iter()`, whose items are already references, that is a reference to a
  reference.
* `flatten` and `flat_map` take iterators, not collections. To flatten a list of lists, use
  `lists.into_iter().flat_map(|list| list.into_iter())`.
* An iterator over references stays valid only while the values it refers to stay where
  they are, like the references themselves.
* A function that returns a chain of adapters writes
  [`-> impl Iterator<Item = T>`](#returning-impl-trait).

### Methods that return another iterator

These methods wrap the iterator in a new one. They do no work until the new iterator is
run:

| Method | Yields |
|---|---|
| `map(f)` | The value that `f` returns for each item. |
| `filter(keep)` | The items for which `keep` returns `true`. |
| `enumerate()` | Pairs of a position, counted from zero, and an item. |
| `filter_map(f)` | The value inside each `Some` that `f` returns. Items for which `f` returns `None` are left out. |
| `map_while(f)` | The value inside each `Some` that `f` returns, until `f` returns the first `None`. |
| `flatten()` | The items of each item, when the items are iterators themselves. |
| `skip_while(test)` | The items from the first one for which `test` returns `false`, that one included. |
| `scan(start, f)` | The values inside the `Some`s that `f` returns. `f` receives a state, which starts as `start` and which `f` can change, and each item. The iterator stops when `f` returns `None`. |
| `inspect(f)` | The same items, each passed to `f` first. |
| `cloned()` | A clone of each item, for an iterator over references. `iter()` yields `&T`, while `collect` into a `Vec<T>` needs `T`: `names.iter().cloned().collect()`. |
| `cycle()` | The items over and over again, from the start each time they run out. |
| `zip(other)` | Pairs of an item from each iterator, as long as both have items. |
| `chain(other)` | The items of this iterator, then those of `other`. |
| `flat_map(f)` | The items of the iterator that `f` returns for each item, one after another. |
| `take(n)` | At most the first `n` items. |
| `skip(n)` | The items after the first `n`. |
| `step_by(n)` | The first item and then every `n`th item after it. |
| `take_while(test)` | The items as long as `test` returns `true`. It stops at the first `false`. |
| `peekable()` | The same items, as a `Peekable`, whose `peek()` returns the next item without taking it. |

### Methods that run the iterator

These methods take items from the iterator. Most run it to its end. `find`, `position`,
`any` and `all` run it only as far as needed.

| Method | Returns |
|---|---|
| `fold(start, f)` | One value made from all items. `f` receives the value so far, which starts as `start`, and each item in turn. |
| `each(f)` | Nothing. It calls `f` with each item. |
| `collect()` | A collection of the items (see [*Collecting items*](#collecting-items)). |
| `count()` | The number of items. |
| `partition(test)` | Two `Vec`s: the items for which `test` returns `true`, and the items for which it returns `false`. |
| `product()` | The items multiplied together, or one when there are none (see [*Sums and products*](#sums-and-products)). |
| `find(test)` | The first item for which `test` returns `true`, or `None`. |
| `position(test)` | The position of the first item for which `test` returns `true`, counted from zero, or `None`. |
| `any(test)` | Whether `test` returns `true` for any item. It stops at the first `true`. |
| `all(test)` | Whether `test` returns `true` for every item. It stops at the first `false`. |
| `last()` | The last item, or `None`. |
| `nth(n)` | The item at position `n`, counted from zero, or `None`. |
| `min()` | The least item by `<`, or `None`. Of equal items, the first. |
| `max()` | The greatest item by `<`, or `None`. Of equal items, the last. |
| `min_by_key(key)` | The item for which `key` returns the least value, or `None`. Of equal items, the first. |
| `max_by_key(key)` | The item for which `key` returns the greatest value, or `None`. Of equal items, the last. |
| `min_by(compare)` | The least item by the `Ordering` that `compare` returns, or `None`. Of equal items, the first. |
| `max_by(compare)` | The greatest item by the `Ordering` that `compare` returns, or `None`. Of equal items, the last. |
| `sum()` | The items added up with `+`, starting from zero (see [*Sums and products*](#sums-and-products)). |
| `sum_from(start)` | The items added up with `+`, starting from `start`. |

The function `core::unzip(pairs)` runs an iterator of pairs to its end and returns two
`Vec`s: the first halves of the pairs and the second halves.

### Sums and products

`sum` adds up items of a type that implements `Add` and `Zero`. `product` multiplies items
of a type that implements `Mul` and `One`. The numbers implement all four.

The items can also be references to a copy type, such as the `&i32` that `iter()` yields.
The result then has the value type:

```ebe
let v: Vec<i32> = (1..5).collect();
let total = v.iter().sum();          // an `i32`, 10
let product = v.iter().product();    // an `i32`, 24
```

A reference to a type that is not a copy type is an error. Write `.cloned()` before `.sum()`
to clone each item. An iterator from `iter_mut()` yields `&mut T`, which `cloned` does not
accept. For such a `T`, write `.map(|item| item.clone())`.

Only a method call such as `it.sum()` accepts references, not `Iterator::sum(it)`.

### Collecting items

`collect` gathers the items into any type that implements `FromIterator`: a `Vec`, a
`Set`, a `Map` (from pairs), a `Deque`, a `Heap`, or a `String` (from `char`s or `str`s).
The type of the variable, a turbofish, or the place where the result is used determines
the collection type:

```ebe
let names: Vec<str> = items.iter().map(|item| item.name).collect();
let unique = words.iter().map(|w| *w).collect::<Set<_>>();
let by_name: Map<str, i32> = items.iter().map(|item| (item.name, item.price)).collect();
let text: String = chars.iter().map(|c| c.to_upper()).collect();
```

### Ranges

A range is a value too. Outside a `for` header and an index, `0..n` is a `core::Range`
and `a..=b` is a `core::RangeInclusive`. Both are iterators over integers, and they have
a `rev()` method that yields the integers in reverse order:

```ebe
let squares: Vec<i32> = (1..=4).map(|x| x * x).collect();   // [1, 4, 9, 16]
let cells = (0..h).flat_map(|y| (0..w).map(|x| (x, y))).collect::<Vec<_>>();
for i in (0..10).rev().step_by(3) { .. }                  // 9 6 3 0
let total = (1..=100).sum();
```

## Returning `impl Trait`

A function can name a trait in place of its result type. The result then has one concrete
type, which the compiler infers from the body. This type is the *hidden type*. It is useful
for a type that is long or cannot be written, such as a chain of iterator adapters:

```ebe
fn evens(v: &Vec<i32>) -> impl Iterator<Item = i32> {
    v.iter().filter(|x| **x % 2 == 0).map(|x| *x)
}

for n in evens(&numbers) { println("{}", n); }
```

* Every `return` and the value of the body must have the same type. To return one of
  several types, return a `Box<dyn Trait>`.
* A generic function has one hidden type for each set of type arguments.
* The caller can use the methods of the named traits and of their supertraits. It knows
  the associated types that the result names, such as `Item = i32`.
* The caller cannot name the hidden type, read its fields or call its other methods.
* Some properties of a type come from its fields and not from a declaration. The caller
  gets them from the hidden type. They are `Send`, `Sync`, whether the type is copied or
  moved, whether it has a destructor, and whether it holds references.
* The traits that Ebe derives for every type also come from the hidden type. They are `Eq`,
  `Ord`, `Hash`, `Fmt` and `Clone`.
* The checks for [dangling and stale references](ownership.md) work as if the hidden type
  were written out.
* The result can have several bounds, such as `impl Shape + Send`. `impl` can also be a
  part of the result, as in `Option<impl Iterator<Item = i32>>` or `(impl Fmt, i32)`.
* A call costs the same as with the type written out.
* An edit of the body that changes the hidden type rechecks the callers.

`impl Trait` is allowed only in the result of a function or an inherent method that has a
body. It is not allowed in a parameter, a field, a `let` or a type alias. A method of a
trait cannot use it either. Declare an [associated
type](#type-parameters-and-associated-types) there, or return a `Box<dyn Trait>`. A function
cannot return a hidden type that contains itself, directly or through another function.

A closure type can be written, so a function that returns a closure names it, as in
`fn adder(n: i32) -> |i32| -> i32`.

Choose between the three forms by who picks the type:

| Form | Who picks the type | Use it when |
|---|---|---|
| A type parameter, `<T: Shape>` | The caller | The function works for any type that the caller has |
| `-> impl Shape` | The function | It returns one type that the caller does not need to name |
| `Box<dyn Shape>` | The program, when it runs | Values of several types share one result, field or list |

## Trait objects

Generic code is compiled once for each type that it is used with. A **trait object** is
the other way to write code for many types. `dyn Shape` is the type of *some* value that
implements `Shape`, whichever type that value has when the program runs. The size of such
a value is not known at compile time, so it is always behind a pointer: `&dyn Shape` and
`&mut dyn Shape` borrow one, and `Box<dyn Shape>` owns one.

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
  an argument, in a `let` with a type, as a result, or as a field. The reference then
  carries a table of its type's methods (a vtable), and is two words wide. A
  `Box<Circle>` becomes a `Box<dyn Shape>` in the same way.
* The conversion also applies inside constructors and literals: to the arguments of
  `Some(..)`, `Ok(..)`, `Err(..)` and other variants, the fields of a struct literal, and
  the elements of an array or a tuple. So
  `let extra: Option<Box<dyn Shape>> = Some(Box::new(circle));` and
  `let all: [&dyn Shape; 2] = [&circle, &square];` both compile.
* It also applies to the result of a function, through the value of its body, its `if`s and
  `match`es, and its `return`s:
  `fn pick(round: bool) -> Box<dyn Shape> { if round { Box::new(circle()) } else { Box::new(square()) } }`.
* It does not apply through a call of a generic function, such as `wrap(Box::new(circle))`
  where an `Option<Box<dyn Shape>>` is expected. Give the argument its type there.
* A method call on a `dyn` value looks up the method's code in that table.
* A `dyn` value converts to a `dyn` value of a supertrait, also a supertrait of a
  supertrait. See [*Converting to a supertrait*](#converting-to-a-supertrait).
* A `dyn` value has the methods of the trait and of its supertraits that meet three
  conditions: they take `&self` or `&mut self`, the method itself has no type parameters,
  and they do not mention `Self` anywhere else.
* A trait cannot be used as a `dyn` type when its impls must provide a method that does
  not meet these conditions. A method with a body that does not meet them is simply not
  available on a `dyn` value.
* `dyn Iterator<Item = i32>` names the associated types of the trait. Every associated
  type must be given.
* A `dyn` value prints with `{}` as the value it holds. It cannot be compared, hashed or
  cloned, and neither can a value that contains one, because nothing can be derived for a
  type that is known only when the program runs.
* Two branches of an `if` are not converted to a `dyn` type automatically. Write the type:
  `let shape: &dyn Shape = if round { &circle } else { &square };`. Without the type,
  `if round { &circle } else { &square }` is an `if` whose branches have two different
  types.
* A reference to a `dyn` value is valid only as long as the value is, like every
  reference.

### Converting to a supertrait

With `trait Shape: Named`, a `&dyn Shape` converts to a `&dyn Named` wherever one is
expected. This conversion is called upcasting.

```ebe
fn label(named: &dyn Named) -> str { named.name() }

let shape: &dyn Shape = &circle;
label(shape);                                      // a `&dyn Shape` where a `&dyn Named` is expected

let owned: Box<dyn Shape> = Box::new(Circle { r: 1.0 });
let named: Box<dyn Named> = owned;                 // drops the `Circle` when it goes
```

* The conversion applies to the pointers that a sized value converts to, such as
  `&mut dyn Shape`, `Box<dyn Shape>`, `Arc<dyn Shape>`, `Weak<dyn Shape>` and
  `*dyn Shape`. It applies in the same places.
* A type parameter `T: ?Sized + Shape` can stand for `dyn Shape`. A `&T` then converts to a
  `&dyn Named` in the same way.
* There is no conversion back from `dyn Named` to `dyn Shape`, because a `dyn` value does
  not record its type. Keep the `&dyn Shape`, or add a method to `Named` that returns one.
* When a trait has one supertrait twice, such as `Holds<i32>` and `Holds<str>`, the
  expected type must name the type argument.
* A marker trait such as `Send` is left behind like any other trait that the new type does
  not name.

### Types without a known size: `?Sized`

A type parameter normally stands for a type whose size is known at compile time.
`T: ?Sized` removes that requirement, so that a `dyn` type can be used for `T`:
`struct Box<T: ?Sized>`, `fn show<T: ?Sized + Shape>(shape: &T)`. Such a `T` can be used
only behind a pointer.

## `Box`

A `Box<T>` holds a value on the heap and owns it. Dropping the box drops the value and
frees its memory. A box is one pointer wide, whatever it holds.

```ebe
enum List { End, Node(i32, Box<List>) }            // a type that holds a value of its own kind

let mut point = Box::new(Point { x: 1, y: 2 });
point.x = 5;                                       // fields and methods of what it holds
println("{} {}", point.sum(), *point);
let back: Point = point.into_inner();              // out of the box again
```

* `Box::new(value)` moves a value to the heap, and `into_inner()` moves it back out.
* The methods and fields of the value in a box are reached through the box. The box's own
  methods are found first.
* `*b` is the value itself. `as_ref()` and `as_mut()` return references to it.
* The value in a box can be changed only through a box that can itself be changed: a
  `mut` variable or a `&mut Box<T>`, not a `&Box<T>`.
* A box compares, orders, hashes, prints and clones like the value it holds.
* A `Box<dyn Shape>` owns a value whose type is known only when the program runs, and
  drops it as that type. It lets a function return "some shape", and lets a `Vec` own
  values of different types.
* A box of an iterator is an iterator, so a function can return an iterator without
  naming its type:

```ebe
fn evens(limit: i32) -> Box<dyn Iterator<Item = i32>> {
    Box::new(numbers(limit).filter(|n| *n % 2 == 0))
}
```

## `Deref`: a value that stands for another

`Box` reaches the value it holds through two traits in `core`. Any type can
implement them:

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

* `*c` is the value that `deref` returns a reference to.
* A method or a field that `c` does not have is looked up on that value, and then on the
  value behind it in turn, so a `Box<Box<T>>` reaches a `T`. The type's own methods, the
  methods of the traits it implements, and its own accessible fields are found first.
* Writing to `*c` or to one of its fields, or calling a `&mut self` method through `c`,
  calls `deref_mut`. Through a type that implements only `Deref`, the value can be read
  but not changed.
* `type Target: ?Sized;` allows the target to be a `dyn` type: `type Target = dyn Shape;`.
  `?Sized` is the only bound that a trait can put on an associated type. Without it, an
  associated type must have a known size.
* Indexing and slicing also look behind the value when its type has no elements itself. A
  `Box<Vec<i32>>` is indexed like the `Vec`.
* Generic code asks for `Deref` with a bound:
  `fn port<P: Deref<Target = Config>>(p: &P) -> u16 { p.port }`.
* A struct whose only field is a pointer to its one `?Sized` type parameter, such as
  `struct Own<T: ?Sized> { ptr: *T }`, converts from `Own<Circle>` to `Own<dyn Shape>`
  wherever an `Own<dyn Shape>` is expected, as `Box` does.
