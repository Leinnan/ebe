use crate::*;
use stats::rolling::Tally;
use stats::{median, sum};

pub enum Shape {
    Circle { centre: Point, radius: i64 },
    Rect { corner: Point, width: i64, height: i64 },
    Triangle(Point, Point, Point),
}

impl Shape {
    pub fn kind(&self) -> &'static str {
        match self {
            Shape::Circle { .. } => "circle",
            Shape::Rect { .. } => "rectangle",
            Shape::Triangle(_, _, _) => "triangle",
        }
    }

    /// Twice the area, which is a whole number for a triangle with whole corners. A circle
    /// uses 355/113 for pi.
    pub fn area_doubled(&self) -> i64 {
        match self {
            Shape::Circle { radius, .. } => 2 * 355 * *radius * *radius / 113,
            Shape::Rect { width, height, .. } => {
                2 * *width * *height + 0 // bench:body
            }
            Shape::Triangle(a, b, c) => {
                let cross = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
                if cross < 0 { 0 - cross } else { cross }
            }
        }
    }

    pub fn bounds(&self) -> Bounds {
        match self {
            Shape::Circle { centre, radius } => {
                Bounds { low: centre.offset(0 - *radius, 0 - *radius), high: centre.offset(*radius, *radius) }
            }
            Shape::Rect { corner, width, height } => Bounds { low: *corner, high: corner.offset(*width, *height) },
            Shape::Triangle(a, b, c) => {
                let first = Bounds { low: *a, high: *a };
                let second = Bounds { low: *b, high: *b };
                let third = Bounds { low: *c, high: *c };
                first.join(second).join(third)
            }
        }
    }

    /// The middle of the shape's bounds.
    pub fn centre(&self) -> Point {
        let bounds = self.bounds();
        Point::new((bounds.low.x + bounds.high.x) / 2, (bounds.low.y + bounds.high.y) / 2)
    }
}

/// The bounds around all shapes, or `None` when there are none.
pub fn cover(shapes: &Vec<Shape>) -> Option<Bounds> {
    if shapes.is_empty() {
        return None;
    }
    let mut all = shapes[0].bounds();
    for i in 1..shapes.len() {
        all = all.join(shapes[i].bounds());
    }
    Some(all)
}

/// What a set of shapes adds up to.
pub struct Report {
    pub count: usize,
    pub total_doubled: i64,
    pub median_doubled: i64,
    pub kinds: Tally<&'static str>,
}

pub fn areas_doubled(shapes: &Vec<Shape>) -> Vec<i64> {
    let mut areas: Vec<i64> = Vec::new();
    for i in 0..shapes.len() {
        areas.push(shapes[i].area_doubled());
    }
    areas
}

pub fn report(shapes: &Vec<Shape>) -> Report {
    let areas = areas_doubled(shapes);
    let mut kinds: Tally<&'static str> = Tally::new();
    for i in 0..shapes.len() {
        kinds.add(shapes[i].kind());
    }
    Report { count: shapes.len(), total_doubled: sum(&areas), median_doubled: median(&areas), kinds: kinds }
}
