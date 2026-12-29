//! Projects that are written by this program instead of by hand, in both languages at once.
//!
//! A generated project is made of many small pieces of ordinary code: structs with methods,
//! enums taken apart by `match`, loops, vectors and calls into other packages. Every piece is
//! written from one template, so the Ebe port and the Rust port are the same program, and its
//! numbers come from a fixed seed, so every run generates the same sources.

use std::collections::BTreeSet;
use std::path::Path;

use crate::project::{API_MARK, BODY_MARK, USED_API_MARK};
use crate::tool::{Lang, PROGRAM};

pub enum Kind {
    /// One project of many packages, each of several files.
    Wide { packages: usize, files: usize, groups: usize },
    /// Many struct types, each used with the generic collections and the derived operations.
    Generic { packages: usize, types: usize },
    /// An application on nine library projects that depend on each other.
    Deps { files: usize, groups: usize },
    /// A game's packages in layers, each using the ones below it: vector math in `f32`, a
    /// trait with a generic function over it, enums with data, maps, and bodies stepped
    /// through ticks, the way a game ported from Rust is written.
    Layered { packages: usize, files: usize, groups: usize },
}

/// A generated project.
pub struct Shape {
    pub name: &'static str,
    pub kind: Kind,
}

/// The generated projects of a run. A quick run leaves out the large ones.
pub fn shapes(quick: bool) -> Vec<Shape> {
    let mut out = vec![
        Shape { name: "gen-deps", kind: Kind::Deps { files: 2, groups: 4 } },
        Shape { name: "gen-wide-s", kind: Kind::Wide { packages: 10, files: 2, groups: 4 } },
        Shape { name: "gen-generic", kind: Kind::Generic { packages: 10, types: 20 } },
    ];
    if !quick {
        out.push(Shape {
            name: "gen-wide-m",
            kind: Kind::Wide { packages: 50, files: 4, groups: 4 },
        });
        out.push(Shape {
            name: "gen-wide-l",
            kind: Kind::Wide { packages: 200, files: 4, groups: 4 },
        });
        out.push(Shape {
            name: "gen-game",
            kind: Kind::Layered { packages: 20, files: 12, groups: 8 },
        });
    }
    out
}

/// One file of a generated project, by its path inside the port.
pub struct Source {
    pub path: String,
    pub text: String,
}

struct Rng(u64);

impl Rng {
    /// A generator for one piece of one project: the same piece always gets the same numbers.
    fn new(name: &str, unit: usize, piece: usize) -> Rng {
        let mut state: u64 = 0xcbf2_9ce4_8422_2325;
        for b in name.bytes() {
            state = (state ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        let mut rng = Rng(state ^ ((unit as u64) << 32) ^ piece as u64);
        rng.below(2);
        rng
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % bound
    }

    /// A small positive number that is safe to divide by.
    fn constant(&mut self) -> String {
        (2 + self.below(96)).to_string()
    }
}

/// Replace every `@name@` in a template. A line that holds nothing but a name whose value is
/// empty disappears.
fn fill(template: &str, vars: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() * 2);
    for line in template.split_inclusive('\n') {
        let mut rest = line;
        let mut filled = String::new();
        while let Some(start) = rest.find('@') {
            let end = start + 1 + rest[start + 1..].find('@').expect("unclosed @ in a template");
            let name = &rest[start + 1..end];
            let value = &vars
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("unknown @{name}@"))
                .1;
            filled.push_str(&rest[..start]);
            filled.push_str(value);
            rest = &rest[end + 1..];
        }
        filled.push_str(rest);
        if filled.trim().is_empty() && !line.trim().is_empty() {
            continue;
        }
        out.push_str(&filled);
    }
    out
}

/// What differs between the two languages in the templates.
fn language(lang: Lang) -> Vec<(&'static str, String)> {
    let (bang, map, derive, show) = match lang {
        Lang::Ebe => ("", "Map", "", "{}"),
        Lang::Rust => (
            "!",
            "HashMap",
            "#[derive(Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]",
            "{:?}",
        ),
    };
    vec![
        ("bang", bang.to_string()),
        ("map", map.to_string()),
        ("derive", derive.to_string()),
        ("show", show.to_string()),
    ]
}

const GROUP: &str = r#"
pub struct Rec@t@ {
    pub a: i64,
    pub b: i64,
    pub tag: i64,
}

impl Rec@t@ {
    pub fn new(seed: i64) -> Rec@t@ {
        Rec@t@ { a: seed * @c1@ + @c2@, b: seed % @c3@ - @c4@, tag: @c5@ }
    }

    pub fn score(&self) -> i64 {
        self.a * @c6@ - self.b * @c7@ + self.tag
    }

    pub fn bump(&mut self, by: i64) {
        self.a += by;
        self.b -= by / @c8@;
        self.tag = (self.tag + by) % @c9@;
    }
}

pub enum Mode@t@ {
    Low,
    Mid(i64),
    High { step: i64, scale: i64 },
}

pub fn pick_@f@(seed: i64) -> Mode@t@ {
    if seed % 3 == 0 {
        Mode@t@::Low
    } else if seed % 3 == 1 {
        Mode@t@::Mid(seed / 2)
    } else {
        Mode@t@::High { step: seed + @c10@, scale: @c11@ }
    }
}

pub fn weigh_@f@(mode: Mode@t@) -> i64 {
    match mode {
        Mode@t@::Low => @c12@,
        Mode@t@::Mid(n) => n * @c13@,
        Mode@t@::High { step, scale } => step * scale + @c14@,
    }
}

pub fn loop_@f@(seed: i64) -> i64 {
    let mut acc: i64 = seed;
    let mut i: i64 = 0;
    while i < @c15@ {
        acc = acc * @c16@ + i;
        if acc % @c17@ == 1 {
            acc = acc - @c18@;
        }
        i += 1;
    }
    acc
}

pub fn list_@f@(seed: i64) -> i64 {
    let mut items: Vec<i64> = Vec::new();
    let mut i: i64 = 0;
    while i < @c19@ {
        items.push(seed * i + @c20@);
        i += 1;
    }
    let mut total: i64 = 0;
    for j in 0..items.len() {
        total = total * @c21@ + items[j];
    }
    total
}

pub fn calc_@f@(seed: i64) -> i64 {
    let mut rec = Rec@t@::new(seed);
    rec.bump(loop_@f@(seed) % @c22@);
    let weight = weigh_@f@(pick_@f@(seed));
    let far: i64 = @far@;@mark@
    rec.score() + weight + list_@f@(seed % @c23@) + far
}
"#;

/// One group of related items: a struct with methods, an enum, and functions that use them.
/// `far` is a call into another package, or `0`.
fn group(name: &str, unit: usize, g: usize, far: &str, marked: bool) -> String {
    let mut rng = Rng::new(name, unit, g);
    let mut vars: Vec<(&str, String)> =
        vec![("t", format!("{unit}x{g}")), ("f", format!("{unit}_{g}"))];
    const NAMES: [&str; 23] = [
        "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10", "c11", "c12", "c13", "c14",
        "c15", "c16", "c17", "c18", "c19", "c20", "c21", "c22", "c23",
    ];
    for name in NAMES {
        // loop counts stay small so that the generated program runs in no time
        let value = if name == "c15" || name == "c19" {
            (3 + rng.below(6)).to_string()
        } else {
            rng.constant()
        };
        vars.push((name, value));
    }
    if marked {
        vars.push(("far", format!("{far} + 0")));
        vars.push(("mark", format!(" {BODY_MARK}")));
    } else {
        vars.push(("far", far.to_string()));
        vars.push(("mark", String::new()));
    }
    fill(GROUP, &vars)
}

/// The function of a package or library that runs every group in it.
fn runner(unit: usize, groups: usize, extra: &[String]) -> String {
    let mut out =
        format!("\npub fn run_{unit}(seed: i64) -> i64 {{\n    let mut total: i64 = seed;\n");
    for g in 0..groups {
        out.push_str(&format!("    total = total * 31 + calc_{unit}_{g}(total % 1000);\n"));
    }
    for call in extra {
        out.push_str(&format!("    total = total * 31 + {call};\n"));
    }
    out.push_str("    total\n}\n");
    out
}

/// `main`: add up what every unit's runner returns and print it.
fn main_file(lang: Lang, imports: &[String], runners: &[String]) -> String {
    let mut out = String::new();
    match lang {
        Lang::Ebe => {
            for import in imports {
                out.push_str(&format!("use {import};\n"));
            }
        }
        Lang::Rust => {
            out.push_str("#![allow(dead_code)]\n\n");
            for import in imports {
                out.push_str(&format!("mod {import};\n"));
            }
        }
    }
    out.push_str("\nfn main() {\n    let mut total: i64 = 17;\n");
    for runner in runners {
        out.push_str(&format!("    total = total * 31 + {runner}(total % 1000);\n"));
    }
    let bang = if lang == Lang::Rust { "!" } else { "" };
    out.push_str(&format!("    println{bang}(\"checksum {{}}\", total);\n}}\n"));
    out
}

fn manifest(lang: Lang, name: &str, deps: &[(String, String)], members: &[String]) -> Source {
    let mut text = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    if lang == Lang::Rust {
        text.push_str("edition = \"2024\"\n");
        if !members.is_empty() {
            let quoted: Vec<String> = members.iter().map(|m| format!("\"{m}\"")).collect();
            text.push_str(&format!("\n[workspace]\nmembers = [{}]\n", quoted.join(", ")));
        }
    }
    if !deps.is_empty() {
        text.push_str("\n[dependencies]\n");
        for (dep, path) in deps {
            text.push_str(&format!("{dep} = {{ path = \"{path}\" }}\n"));
        }
    }
    let path = if lang == Lang::Ebe { "ebe.toml" } else { "Cargo.toml" };
    Source { path: path.to_string(), text }
}

/// A Rust module that stands for an Ebe package: its files share one namespace.
fn module_listing(files: usize) -> String {
    let mut out = String::new();
    for f in 0..files {
        out.push_str(&format!("mod part{f};\n"));
    }
    out.push('\n');
    for f in 0..files {
        out.push_str(&format!("pub use self::part{f}::*;\n"));
    }
    out
}

/// An odd-numbered group to call into: those make no calls themselves, so no call chain
/// grows longer than one step.
fn callee(g: usize, unit: usize, per_unit: usize) -> usize {
    ((g + unit) % (per_unit / 2)) * 2 + 1
}

fn wide(lang: Lang, name: &str, packages: usize, files: usize, groups: usize) -> Vec<Source> {
    let ext = lang.extension();
    let per_package = files * groups;
    let mut out = vec![manifest(lang, PROGRAM, &[], &[])];
    for p in 0..packages {
        for f in 0..files {
            let mut imports = BTreeSet::new();
            let mut body = String::new();
            for k in 0..groups {
                let g = f * groups + k;
                let far = if p > 0 && g.is_multiple_of(2) {
                    let q = p - 1 - (g / 2) % p.min(4);
                    imports.insert(q);
                    format!("pkg{q:03}::calc_{q}_{}(seed % 1000)", callee(g, p, per_package))
                } else {
                    "0".to_string()
                };
                body.push_str(&group(name, p, g, &far, p == packages / 2 && g == 0));
            }
            if f == files - 1 {
                // every package also uses the first one, which makes it the widely imported one
                let extra = if p > 0 {
                    imports.insert(0);
                    vec!["pkg000::calc_0_1(total % 1000) + pkg000::bench_used()[0]".to_string()]
                } else {
                    Vec::new()
                };
                body.push_str(&runner(p, per_package, &extra));
            }
            let mut text = String::new();
            if lang == Lang::Rust && files > 1 {
                text.push_str("use super::*;\n");
            }
            for q in imports {
                text.push_str(&match lang {
                    Lang::Ebe => format!("use pkg{q:03};\n"),
                    Lang::Rust => format!("use crate::pkg{q:03};\n"),
                });
            }
            if p == 0 && f == 0 {
                text.push_str(&format!("{API_MARK}\n"));
                text.push_str(&format!(
                    "pub fn bench_used() -> [i64; 1] {{ [0; 1] }} {USED_API_MARK}\n"
                ));
            }
            text.push_str(&body);
            out.push(Source { path: format!("src/pkg{p:03}/part{f}.{ext}"), text });
        }
        if lang == Lang::Rust {
            out.push(Source { path: format!("src/pkg{p:03}/mod.rs"), text: module_listing(files) });
        }
    }
    let imports: Vec<String> = (0..packages).map(|p| format!("pkg{p:03}")).collect();
    let runners: Vec<String> = (0..packages).map(|p| format!("pkg{p:03}::run_{p}")).collect();
    out.push(Source { path: format!("src/main.{ext}"), text: main_file(lang, &imports, &runners) });
    out
}

/// Which libraries each library of the `Deps` shape uses: one base, four in the middle that
/// use it, four on top that each use two of the middle ones.
const LIBRARY_DEPS: [&[usize]; 9] =
    [&[], &[0], &[0], &[0], &[0], &[1, 2], &[2, 3], &[3, 4], &[4, 1]];
const TOP_LIBRARIES: [usize; 4] = [5, 6, 7, 8];

fn deps(lang: Lang, name: &str, files: usize, groups: usize) -> Vec<Source> {
    let ext = lang.extension();
    let per_library = files * groups;
    let members: Vec<String> = (0..LIBRARY_DEPS.len()).map(|l| format!("deps/lib{l}")).collect();
    let direct: Vec<(String, String)> =
        TOP_LIBRARIES.iter().map(|l| (format!("lib{l}"), format!("deps/lib{l}"))).collect();
    let mut out = vec![manifest(lang, PROGRAM, &direct, &members)];
    for (l, uses) in LIBRARY_DEPS.iter().enumerate() {
        let dir = format!("deps/lib{l}");
        let needed: Vec<(String, String)> =
            uses.iter().map(|d| (format!("lib{d}"), format!("../lib{d}"))).collect();
        let mut library = manifest(lang, &format!("lib{l}"), &needed, &[]);
        library.path = format!("{dir}/{}", library.path);
        out.push(library);
        for f in 0..files {
            let mut imports = BTreeSet::new();
            let mut body = String::new();
            for k in 0..groups {
                let g = f * groups + k;
                let far = if !uses.is_empty() && g.is_multiple_of(2) {
                    let d = uses[(g / 2) % uses.len()];
                    imports.insert(d);
                    format!("lib{d}::calc_{d}_{}(seed % 1000)", callee(g, l, per_library))
                } else {
                    "0".to_string()
                };
                body.push_str(&group(name, l, g, &far, l == 2 && g == 0));
            }
            if f == files - 1 {
                // a library's runner also runs the libraries below it, so that all of them
                // contribute to what the program prints
                let below: Vec<String> =
                    uses.iter().map(|d| format!("lib{d}::run_{d}(total % 1000)")).collect();
                imports.extend(uses.iter().copied());
                body.push_str(&runner(l, per_library, &below));
            }
            let mut text = String::new();
            match lang {
                // a Rust crate names the crates it depends on without importing them
                Lang::Rust => text.push_str("use crate::*;\n"),
                Lang::Ebe => {
                    for d in imports {
                        text.push_str(&format!("use lib{d};\n"));
                    }
                }
            }
            if l == 0 && f == 0 {
                text.push_str(&format!("{API_MARK}\n"));
            }
            text.push_str(&body);
            out.push(Source { path: format!("{dir}/src/part{f}.{ext}"), text });
        }
        if lang == Lang::Rust {
            out.push(Source { path: format!("{dir}/src/lib.rs"), text: module_listing(files) });
        }
    }
    let runners: Vec<String> = TOP_LIBRARIES.iter().map(|l| format!("lib{l}::run_{l}")).collect();
    let text = match lang {
        Lang::Ebe => {
            let imports: Vec<String> = TOP_LIBRARIES.iter().map(|l| format!("lib{l}")).collect();
            main_file(lang, &imports, &runners)
        }
        Lang::Rust => main_file(lang, &[], &runners),
    };
    out.push(Source { path: format!("src/main.{ext}"), text });
    out
}

const ITEM: &str = r#"
@derive@
pub struct Item@i@ {
    pub id: i64,
    pub name: String,
    pub tags: Vec<i64>,
    pub extra: Option<i64>,
    pub more: @more_type@,
}

pub fn make_@i@(seed: i64) -> Item@i@ {
    let mut tags: Vec<i64> = Vec::new();
    tags.push(seed);
    tags.push(seed * @c1@);
    let extra: Option<i64> = if seed % 2 == 0 { Some(seed) } else { None };
    Item@i@ { id: seed + @c2@, name: format@bang@("item{}", seed % 10), tags: tags, extra: extra, more: @more_value@ }
}

pub fn use_@i@(seed: i64) -> i64 {
    let mut items: Vec<Item@i@> = Vec::new();
    let mut n: i64 = 0;
    while n < 4 {
        items.push(make_@i@(seed - n));
        n += 1;
    }
    let copy = items.clone();
    let mut total: i64 = @start@;@mark@
    if copy == items {
        total += @c4@;
    }
    items.sort();
    total += items[0].id;
    let mut by_id: @map@<i64, Item@i@> = @map@::new();
    let mut seen: @map@<Item@i@, i64> = @map@::new();
    for j in 0..copy.len() {
        by_id.insert(copy[j].id, copy[j].clone());
        seen.insert(copy[j].clone(), copy[j].id);
    }
    if let Some(found) = by_id.get(&(seed + @c2@)) {
        total += found.tags.len() as i64;
    }
    total += seen.len() as i64;
    let last: Option<Item@i@> = items.pop();
    if let Some(item) = last {
        let id = item.id;
        if format@bang@("@show@", item).len() > 10 {
            total += id;
        }
    }
    total + (items.len() as i64)
}
"#;

fn generic(lang: Lang, name: &str, packages: usize, types: usize) -> Vec<Source> {
    let ext = lang.extension();
    let mut out = vec![manifest(lang, PROGRAM, &[], &[])];
    for k in 0..packages {
        let mut text = String::new();
        if lang == Lang::Rust {
            text.push_str("use std::collections::HashMap;\n");
        }
        if k == 0 {
            text.push_str(&format!("{API_MARK}\n"));
        }
        let mut run =
            format!("\npub fn run_{k}(seed: i64) -> i64 {{\n    let mut total: i64 = seed;\n");
        for t in 0..types {
            let i = k * types + t;
            let mut rng = Rng::new(name, k, t);
            let mut vars = language(lang);
            vars.push(("i", i.to_string()));
            for c in ["c1", "c2", "c3", "c4"] {
                vars.push((c, rng.constant()));
            }
            let c3 = vars.iter().find(|(n, _)| *n == "c3").expect("just pushed").1.clone();
            let (more_type, more_value) = match i % 3 {
                0 => ("bool".to_string(), "seed % 3 == 0".to_string()),
                1 => ("i64".to_string(), format!("seed * {c3}")),
                _ => ("(i64, i64)".to_string(), format!("(seed, seed + {c3})")),
            };
            vars.push(("more_type", more_type));
            vars.push(("more_value", more_value));
            let marked = k == packages / 2 && t == 0;
            vars.push(("start", "0".to_string()));
            vars.push(("mark", if marked { format!(" {BODY_MARK}") } else { String::new() }));
            text.push_str(&fill(ITEM, &vars));
            run.push_str(&format!("    total = total * 31 + use_{i}(total % 1000);\n"));
        }
        run.push_str("    total\n}\n");
        text.push_str(&run);
        out.push(Source { path: format!("src/kind{k:02}/items.{ext}"), text });
        if lang == Lang::Rust {
            out.push(Source {
                path: format!("src/kind{k:02}/mod.rs"),
                text: "mod items;\n\npub use self::items::*;\n".into(),
            });
        }
    }
    let imports: Vec<String> = (0..packages).map(|k| format!("kind{k:02}")).collect();
    let runners: Vec<String> = (0..packages).map(|k| format!("kind{k:02}::run_{k}")).collect();
    out.push(Source { path: format!("src/main.{ext}"), text: main_file(lang, &imports, &runners) });
    out
}

/// What differs between the two languages in the templates of the `Layered` shape.
fn game_language(lang: Lang) -> Vec<(&'static str, String)> {
    let (copy, ops, map) = match lang {
        Lang::Ebe => ("#[copy]", "", "Map"),
        Lang::Rust => ("#[derive(Clone, Copy)]", "std::ops::", "HashMap"),
    };
    vec![("copy", copy.to_string()), ("ops", ops.to_string()), ("map", map.to_string())]
}

/// The bottom of the `Layered` shape: a vector type, a trait and a generic function over it.
const GAME_BASE: &str = r#"
@copy@
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl V3 {
    pub fn new(x: f32, y: f32, z: f32) -> V3 {
        V3 { x: x, y: y, z: z }
    }

    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalize_or_zero(self) -> V3 {
        let len = self.length();
        if len > 0.0 { self * (1.0 / len) } else { V3::new(0.0, 0.0, 0.0) }
    }
}

impl @ops@Add<V3> for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        V3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl @ops@Sub<V3> for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl @ops@Mul<f32> for V3 {
    type Output = V3;
    fn mul(self, s: f32) -> V3 {
        V3::new(self.x * s, self.y * s, self.z * s)
    }
}

pub trait Tick {
    fn tick(&mut self, dt: f32);
}

pub fn tick_all<T: Tick>(items: &mut Vec<T>, dt: f32, ticks: i64) {
    let mut t: i64 = 0;
    while t < ticks {
        for item in items.iter_mut() {
            item.tick(dt);
        }
        t += 1;
    }
}
"#;

const GAME_GROUP: &str = r#"
@copy@
pub enum State@t@ {
    Idle,
    Moving(f32),
    Boost { power: f32, left: f32 },
}

@copy@
pub struct Body@t@ {
    pub pos: V3,
    pub vel: V3,
    pub mass: f32,
    pub heat: f32,
    pub state: State@t@,
}

impl Body@t@ {
    pub fn new(seed: i64) -> Body@t@ {
        let s = (seed % @c1@) as f32;
        let state = if seed % 3 == 0 {
            State@t@::Idle
        } else if seed % 3 == 1 {
            State@t@::Moving(s * 0.25)
        } else {
            State@t@::Boost { power: @c2@.0, left: s * 0.1 }
        };
        Body@t@ { pos: V3::new(s, @c3@.0, 0.0), vel: V3::new(1.0, 0.0, s * 0.5), mass: @c4@.0, heat: 0.0, state: state }
    }

    pub fn energy(&self) -> f32 {
        0.5 * self.mass * self.vel.dot(self.vel) + self.heat
    }
}

impl Tick for Body@t@ {
    fn tick(&mut self, dt: f32) {
        let push = match self.state {
            State@t@::Idle => 0.0,
            State@t@::Moving(speed) => speed,
            State@t@::Boost { power, left } => {
                if left > 0.0 { power } else { 0.0 }
            }
        };
        if let State@t@::Boost { power, left } = self.state {
            self.state = State@t@::Boost { power: power, left: left - dt };
        }
        let gravity = V3::new(0.0, -9.81, 0.0);
        let drag = self.vel * (-0.01 * self.vel.length());
        let forward = self.vel.normalize_or_zero();
        let accel = gravity + drag + forward * (push / self.mass);
        self.vel = self.vel + accel * dt;
        self.pos = self.pos + self.vel * dt;
        if self.pos.y < 0.0 {
            self.pos.y = 0.0;
            self.vel.y = 0.0 - self.vel.y * 0.5;
            self.heat = self.heat + 0.01;
        }
    }
}

pub fn spawn_@f@(seed: i64) -> Vec<Body@t@> {
    let mut bodies: Vec<Body@t@> = Vec::new();
    let mut i: i64 = 0;
    while i < @n@ {
        bodies.push(Body@t@::new(seed + i * @c5@));
        i += 1;
    }
    bodies
}

pub fn energy_@f@(bodies: &Vec<Body@t@>) -> f32 {
    let mut total: f32 = 0.0;
    for b in bodies.iter() {
        total = total + b.energy();
    }
    total
}

pub fn score_@f@(seed: i64) -> i64 {
    let mut bodies = spawn_@f@(seed);
    tick_all(&mut bodies, 1.0 / 64.0, @ticks@);
    let mut grid: @map@<i64, i64> = @map@::new();
    for b in bodies.iter() {
        let cell = (b.pos.x as i64) / @c6@;
        let count = match grid.get(&cell) {
            Some(n) => *n,
            None => 0,
        };
        grid.insert(cell, count + 1);
    }
    let far: i64 = @far@;@mark@
    (energy_@f@(&bodies) as i64) % @c7@ + grid.len() as i64 + far
}
"#;

/// One group of the `Layered` shape: a body type stepped by the base's `Tick`, and functions
/// that make, step and score a few of them. `far` is a call into a lower package, or `0`.
fn game_group(lang: Lang, name: &str, unit: usize, g: usize, far: &str, marked: bool) -> String {
    let mut rng = Rng::new(name, unit, g);
    let mut vars = game_language(lang);
    vars.push(("t", format!("{unit}x{g}")));
    vars.push(("f", format!("{unit}_{g}")));
    for c in ["c1", "c2", "c3", "c4", "c5", "c6", "c7"] {
        vars.push((c, rng.constant()));
    }
    // the bodies and ticks stay few so that the generated program runs in no time
    vars.push(("n", (2 + rng.below(4)).to_string()));
    vars.push(("ticks", (4 + rng.below(8)).to_string()));
    if marked {
        vars.push(("far", format!("{far} + 0")));
        vars.push(("mark", format!(" {BODY_MARK}")));
    } else {
        vars.push(("far", far.to_string()));
        vars.push(("mark", String::new()));
    }
    fill(GAME_GROUP, &vars)
}

/// The lower package that group `g` of package `p` calls into: any of those below it, so the
/// packages form layers with many edges between them, as a game's crates do.
fn lower(p: usize, g: usize) -> usize {
    (g * 7 + p * 3) % p
}

fn layered(lang: Lang, name: &str, packages: usize, files: usize, groups: usize) -> Vec<Source> {
    let ext = lang.extension();
    let per_package = files * groups;
    let mut out = vec![manifest(lang, PROGRAM, &[], &[])];
    for p in 0..packages {
        for f in 0..files {
            let mut imports = BTreeSet::new();
            let mut body = String::new();
            if p == 0 && f == 0 {
                body.push_str(&fill(GAME_BASE, &game_language(lang)));
            }
            for k in 0..groups {
                let g = f * groups + k;
                let far = if p > 0 && g.is_multiple_of(2) {
                    let q = lower(p, g);
                    imports.insert(q);
                    format!("pkg{q:03}::score_{q}_{}(seed % 1000)", callee(g, p, per_package))
                } else {
                    "0".to_string()
                };
                body.push_str(&game_group(lang, name, p, g, &far, p == packages / 2 && g == 0));
            }
            if f == files - 1 {
                let mut run = format!(
                    "\npub fn run_{p}(seed: i64) -> i64 {{\n    let mut total: i64 = seed;\n"
                );
                for g in 0..per_package {
                    run.push_str(&format!(
                        "    total = (total * 31 + score_{p}_{g}(total % 1000)) % 1000000007;\n"
                    ));
                }
                if p > 0 {
                    imports.insert(0);
                    run.push_str("    total = (total * 31 + pkg000::score_0_1(total % 1000) + pkg000::bench_used()[0]) % 1000000007;\n");
                }
                run.push_str("    total\n}\n");
                body.push_str(&run);
            }
            let mut text = String::new();
            if lang == Lang::Rust {
                if files > 1 {
                    text.push_str("use super::*;\n");
                }
                text.push_str("use std::collections::HashMap;\n");
            }
            if p > 0 {
                text.push_str(&match lang {
                    Lang::Ebe => "use pkg000::{Tick, V3, tick_all};\n".to_string(),
                    Lang::Rust => "use crate::pkg000::{Tick, V3, tick_all};\n".to_string(),
                });
            }
            for q in imports {
                text.push_str(&match lang {
                    Lang::Ebe => format!("use pkg{q:03};\n"),
                    Lang::Rust => format!("use crate::pkg{q:03};\n"),
                });
            }
            if p == 0 && f == 0 {
                text.push_str(&format!("{API_MARK}\n"));
                text.push_str(&format!(
                    "pub fn bench_used() -> [i64; 1] {{ [0; 1] }} {USED_API_MARK}\n"
                ));
            }
            text.push_str(&body);
            out.push(Source { path: format!("src/pkg{p:03}/part{f}.{ext}"), text });
        }
        if lang == Lang::Rust {
            out.push(Source { path: format!("src/pkg{p:03}/mod.rs"), text: module_listing(files) });
        }
    }
    let mut main = String::new();
    for p in 0..packages {
        main.push_str(&match lang {
            Lang::Ebe => format!("use pkg{p:03};\n"),
            Lang::Rust => format!("mod pkg{p:03};\n"),
        });
    }
    if lang == Lang::Rust {
        main.insert_str(0, "#![allow(dead_code)]\n\n");
    }
    main.push_str("\nfn main() {\n    let mut total: i64 = 17;\n");
    for p in 0..packages {
        main.push_str(&format!(
            "    total = (total * 31 + pkg{p:03}::run_{p}(total % 1000)) % 1000000007;\n"
        ));
    }
    let bang = if lang == Lang::Rust { "!" } else { "" };
    main.push_str(&format!("    println{bang}(\"checksum {{}}\", total);\n}}\n"));
    out.push(Source { path: format!("src/main.{ext}"), text: main });
    out
}

/// Every file of one port of a generated project.
pub fn sources(shape: &Shape, lang: Lang) -> Vec<Source> {
    match shape.kind {
        Kind::Wide { packages, files, groups } => wide(lang, shape.name, packages, files, groups),
        Kind::Generic { packages, types } => generic(lang, shape.name, packages, types),
        Kind::Deps { files, groups } => deps(lang, shape.name, files, groups),
        Kind::Layered { packages, files, groups } => {
            layered(lang, shape.name, packages, files, groups)
        }
    }
}

/// Write both ports of a generated project under `root`.
pub fn write(shape: &Shape, root: &Path) -> Result<(), String> {
    for lang in [Lang::Ebe, Lang::Rust] {
        for source in sources(shape, lang) {
            let path = root.join(lang.dir()).join(&source.path);
            let dir = path.parent().expect("a file inside the port");
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            std::fs::write(&path, &source.text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(sources: &[Source], needle: &str) -> usize {
        sources.iter().map(|s| s.text.matches(needle).count()).sum()
    }

    #[test]
    fn a_template_line_with_an_empty_value_disappears() {
        let vars = [("a", String::new()), ("b", "x".to_string())];
        assert_eq!(fill("@a@\nlet @b@ = 1;@a@\n\n", &vars), "let x = 1;\n\n");
    }

    #[test]
    fn every_port_has_one_of_each_marker() {
        for shape in shapes(true) {
            for lang in [Lang::Ebe, Lang::Rust] {
                let sources = sources(&shape, lang);
                assert_eq!(count(&sources, BODY_MARK), 1, "{} {lang:?}", shape.name);
                assert_eq!(count(&sources, API_MARK), 1, "{} {lang:?}", shape.name);
            }
        }
    }

    #[test]
    fn the_same_shape_generates_the_same_sources() {
        let shape = &shapes(true)[1];
        let first: Vec<String> = sources(shape, Lang::Ebe).into_iter().map(|s| s.text).collect();
        let second: Vec<String> = sources(shape, Lang::Ebe).into_iter().map(|s| s.text).collect();
        assert_eq!(first, second);
    }

    #[test]
    fn the_ports_differ_only_where_the_languages_do() {
        let shape = &shapes(true)[1];
        let ebe = sources(shape, Lang::Ebe);
        let rust = sources(shape, Lang::Rust);
        let part = |sources: &[Source], path: &str| {
            let text = &sources.iter().find(|s| s.path == path).expect("the file exists").text;
            text.lines().filter(|line| !line.starts_with("use ")).collect::<Vec<_>>().join("\n")
        };
        assert_eq!(part(&ebe, "src/pkg003/part1.ebe"), part(&rust, "src/pkg003/part1.rs"));
    }

    #[test]
    fn the_large_shapes_are_left_out_of_a_quick_run() {
        let names = |quick| shapes(quick).iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(true), ["gen-deps", "gen-wide-s", "gen-generic"]);
        assert_eq!(names(false).len(), 6);
    }
}
