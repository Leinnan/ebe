//! Ranges as values and the iterator adapters of `core::Iterator`: what the compiler rejects.
//! How they behave is tested in `core/range_test.ebe` and `core/iter_test.ebe`.

mod common;

use common::errors;

#[test]
fn a_range_value_needs_both_bounds_and_integers() {
    let out = errors(
        r#"
fn main() {
    let a = 3..;
}
fn floats() {
    let b = 1.5..2.5;
}
"#,
    );
    assert!(out.contains("needs both its bounds"), "{out}");
    assert!(out.contains("integer"), "{out}");
}

#[test]
fn sum_of_references_that_cannot_be_taken_as_values_is_one_error() {
    let out = errors(
        r#"
use core::Zero;
struct Money { cents: i64 }
impl Add<Money> for Money { type Output = Money; fn add(self, other: Money) -> Money { Money { cents: self.cents + other.cents } } }
impl Zero for Money { fn zero() -> Money { Money { cents: 0 } } }
struct Name;
fn main() {
    let prices: Vec<Money> = Vec::new();
    let total: Money = prices.iter().sum();
    let mut names: Vec<Name> = Vec::new();
    let joined: i32 = names.iter().sum();
    let folded = names.iter_mut().product();
}
fn changed(prices: &mut Vec<Money>) -> Money { prices.iter_mut().sum() }
"#,
    );
    assert_eq!(out.matches(": Error:").count(), 4, "{out}");
    for expected in [
        "`sum` needs values, but the items are `&Money` and `Money` is not a copy type; write `.cloned()` before `.sum()`",
        "cannot `sum` items of type `&Name`: `Name` does not implement `Add<Name>` and `Zero`",
        "cannot `product` items of type `&mut Name`: `Name` does not implement `Mul<Name>` and `One`",
        "items are `&mut Money` and `Money` is not a copy type; write `.map(|item| item.clone())` before `.sum()`",
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
}

#[test]
fn a_method_named_sum_of_another_trait_is_left_alone() {
    let output = common::run(
        r#"
trait Total { fn sum(self) -> usize; fn product(&self) -> usize; }
struct Basket { items: usize }
impl Total for Basket {
    fn sum(self) -> usize { self.items }
    fn product(&self) -> usize { self.items * 2 }
}

fn both<T: Total>(value: T) -> (usize, usize) { (value.product(), value.sum()) }

fn main() {
    let basket = Basket { items: 7 };
    println("{} {}", basket.product(), basket.sum());
    println("{:?}", both(Basket { items: 1 }));
}
"#,
    );
    assert_eq!(output.stdout, "14 7\n(2, 1)\n", "{}", output.stderr);
}
