use geometry::{Point, Shape};

/// A source of numbers that is the same on every run.
pub struct Dice {
    state: u64,
}

impl Dice {
    pub fn new(seed: u64) -> Dice {
        Dice { state: seed }
    }

    pub fn roll(&mut self, sides: i64) -> i64 {
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.state >> 33) % (sides as u64)) as i64
    }

    fn point(&mut self, reach: i64) -> Point {
        let x = self.roll(reach);
        let y = self.roll(reach);
        Point::new(x, y)
    }
}

/// `count` shapes scattered over a square of `reach` units.
pub fn scatter(dice: &mut Dice, count: usize, reach: i64) -> Vec<Shape> {
    let mut shapes: Vec<Shape> = Vec::new();
    for _i in 0..count {
        let kind = dice.roll(3);
        let at = dice.point(reach);
        if kind == 0 {
            let radius = 1 + dice.roll(9);
            shapes.push(Shape::Circle { centre: at, radius: radius });
        } else if kind == 1 {
            let width = 1 + dice.roll(12);
            let height = 1 + dice.roll(12);
            shapes.push(Shape::Rect { corner: at, width: width, height: height });
        } else {
            let second = at.offset(1 + dice.roll(10), dice.roll(4));
            let third = at.offset(dice.roll(4), 1 + dice.roll(10));
            shapes.push(Shape::Triangle(at, second, third));
        }
    }
    shapes
}
