// An application on top of three libraries that are projects of their own: `geometry`,
// which itself uses `stats`, and `textkit`.

#![allow(dead_code)]

mod scene;

use geometry::{Point, Shape, areas_doubled, cover, report};
use scene::{Dice, scatter};
use stats::rolling::{longest_rise, means};
use stats::{best, histogram, mean_milli, spread};
use textkit::table::{Align, Table};
use textkit::{bar, title_case, wrap};

const SHAPES: usize = 48;
const REACH: i64 = 200;

/// Half of a doubled area with one decimal: `7` is `3.5`.
fn halved(doubled: i64) -> String {
    format!("{}.{}", doubled / 2, (doubled % 2) * 5)
}

fn milli(value: i64) -> String {
    format!("{}.{:03}", value / 1000, value % 1000)
}

fn shape_table(shapes: &Vec<Shape>, rows: usize) -> Table {
    let mut table = Table::new();
    table.column("#", Align::Right);
    table.column("Kind", Align::Left);
    table.column("Centre", Align::Left);
    table.column("Area", Align::Right);
    table.column("From origin", Align::Right);
    let origin = Point::new(0, 0);
    for i in 0..rows {
        let shape = &shapes[i];
        let centre = shape.centre();
        let mut cells: Vec<String> = Vec::new();
        cells.push(format!("{}", i + 1));
        cells.push(title_case(shape.kind()));
        cells.push(format!("{}, {}", centre.x, centre.y));
        cells.push(halved(shape.area_doubled()));
        cells.push(format!("{}", centre.manhattan(origin)));
        table.row(cells);
    }
    table
}

fn main() {
    let mut dice = Dice::new(99);
    let shapes = scatter(&mut dice, SHAPES, REACH);
    let summary = report(&shapes);
    println!(
        "{} shapes, total area {}, median area {}",
        summary.count,
        halved(summary.total_doubled),
        halved(summary.median_doubled)
    );
    for i in 0..summary.kinds.len() {
        println!("  {:<10} {:>3}", *summary.kinds.item(i), summary.kinds.count(i));
    }
    println!("  triangles again: {}", summary.kinds.count_of(&"triangle"));

    let table = shape_table(&shapes, 10);
    for line in &table.render() {
        println!("{}", line.as_str());
    }

    let areas = areas_doubled(&shapes);
    if let Some(range) = spread(&areas) {
        println!("areas from {} to {}, mean {}", halved(range.low), halved(range.high), milli(mean_milli(&areas) / 2));
    }
    let counts = histogram(&areas, 6);
    for i in 0..counts.len() {
        println!("  bucket {} {:>3} {}", i + 1, counts[i], bar(counts[i], 1, "#"));
    }
    let smoothed = means(&areas, 8);
    println!("{} windows of 8, longest rise {} of {}", smoothed.len(), longest_rise(&smoothed), longest_rise(&areas));
    if let Some(at) = best(&shapes, |shape| shape.area_doubled()) {
        println!("largest is #{}, a {} of {}", at + 1, shapes[at].kind(), halved(shapes[at].area_doubled()));
    }
    if let Some(all) = cover(&shapes) {
        let note = format!(
            "all shapes fit in a box {} wide and {} high whose corner nearest the origin is at {}, {}",
            all.width(),
            all.height(),
            all.low.x,
            all.low.y
        );
        for line in &wrap(note.as_str(), 36) {
            println!("  | {}", line.as_str());
        }
    }
}
