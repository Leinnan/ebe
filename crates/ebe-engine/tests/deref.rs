//! `Deref` and `DerefMut`: a value that stands for another one it gives access to.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn boxes_change_through_a_box_that_can_change() {
    let diags = errors(
        r#"
struct Point { x: i32, y: i32 }
impl Point { fn bump(&mut self) { self.x += 1; } }

fn peek(b: &Box<Point>) {
    b.x = 1;
    b.bump();
}

fn main() {
    let b = Box::new(Point { x: 1, y: 2 });
    b.x = 5;
    b.bump();
    *b = Point { x: 0, y: 0 };
    peek(&b);
}
"#,
    );
    has(&diags, "src/main.ebe:6: Error: cannot assign to data behind a `&` reference; use `&mut`");
    has(
        &diags,
        "src/main.ebe:7: Error: cannot borrow as mutable data behind a `&` reference; use `&mut`",
    );
    has(&diags, "src/main.ebe:12: Error: cannot assign to `b`: it is not declared `mut`");
    has(&diags, "src/main.ebe:13: Error: cannot borrow as mutable `b`: it is not declared `mut`");
    has(&diags, "src/main.ebe:14: Error: cannot assign to `b`: it is not declared `mut`");
    assert_eq!(diags.matches("Error:").count(), 5, "{diags}");
}

#[test]
fn a_type_can_give_its_value_to_read_only() {
    let diags = errors(
        r#"
struct Point { x: i32 }
impl Point { fn bump(&mut self) { self.x += 1; } }

struct Shared { value: Point }
impl Deref for Shared {
    type Target = Point;
    fn deref(&self) -> &Point { &self.value }
}

fn main() {
    let mut s = Shared { value: Point { x: 1 } };
    println("{}", s.x);
    s.x = 2;
    s.bump();
}
"#,
    );
    has(&diags, "src/main.ebe:14: Error: `Shared` does not implement `DerefMut`");
    has(&diags, "src/main.ebe:15: Error: `Shared` does not implement `DerefMut`");
    assert_eq!(diags.matches("Error:").count(), 2, "{diags}");
}

#[test]
fn what_an_associated_type_may_be() {
    let diags = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
trait Holder { type Held; fn held(&self) -> &Self::Held; }
struct Any { shape: Box<dyn Shape> }
impl<T: ?Sized> Holder for Box<T> {
    type Held = T;
    fn held(&self) -> &T { self.as_ref() }
}
impl Deref for Any {
    type Target = dyn Shape;
    fn deref(&self) -> &dyn Shape { self.shape.as_ref() }
}
trait Odd { type Out: Fmt; }

fn copy_out<P: Deref>(p: &P) {
    let value = *p.deref();
}

fn main() {}
"#,
    );
    has(
        &diags,
        "src/main.ebe:6: Error: `Held` cannot be a type without a size of its own: trait `Holder` does \
         not declare it `?Sized`",
    );
    has(&diags, "src/main.ebe:13: Error: the only thing a trait can say of an associated type");
    has(
        &diags,
        "src/main.ebe:16: Error: `value` would be a value of type `P::Target`, which may be a `dyn` type",
    );
}

#[test]
fn a_type_that_gives_access_to_itself_has_no_end() {
    let diags = errors(
        r#"
struct Ring { n: i32 }
impl Deref for Ring {
    type Target = Ring;
    fn deref(&self) -> &Ring { self }
}
fn main() {
    let r = Ring { n: 1 };
    r.missing();
    println("{}", r.absent);
}
"#,
    );
    has(&diags, "src/main.ebe:9: Error:");
    has(&diags, "src/main.ebe:10: Error:");
}
