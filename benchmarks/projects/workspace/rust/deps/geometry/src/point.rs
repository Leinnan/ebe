#[derive(Clone, Copy, PartialEq)]
pub struct Point {
    pub x: i64,
    pub y: i64,
}

impl Point {
    pub fn new(x: i64, y: i64) -> Point {
        Point { x: x, y: y }
    }

    pub fn offset(self, dx: i64, dy: i64) -> Point {
        Point { x: self.x + dx, y: self.y + dy }
    }

    /// Distance to `other` along the axes.
    pub fn manhattan(self, other: Point) -> i64 {
        distance(self.x, other.x) + distance(self.y, other.y)
    }
}

fn distance(a: i64, b: i64) -> i64 {
    if a > b { a - b } else { b - a }
}

/// The smallest upright rectangle around something.
#[derive(Clone, Copy, PartialEq)]
pub struct Bounds {
    pub low: Point,
    pub high: Point,
}

impl Bounds {
    pub fn width(self) -> i64 {
        self.high.x - self.low.x
    }

    pub fn height(self) -> i64 {
        self.high.y - self.low.y
    }

    /// The bounds around both this and `other`.
    pub fn join(self, other: Bounds) -> Bounds {
        Bounds {
            low: Point::new(lower(self.low.x, other.low.x), lower(self.low.y, other.low.y)),
            high: Point::new(higher(self.high.x, other.high.x), higher(self.high.y, other.high.y)),
        }
    }
}

fn lower(a: i64, b: i64) -> i64 {
    if a < b { a } else { b }
}

fn higher(a: i64, b: i64) -> i64 {
    if a > b { a } else { b }
}
