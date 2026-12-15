/**
 * The language comparisons, design principles and trade-offs on `/why-ebe/`. Every code sample
 * here compiles: the Ebe ones with `ebe check`, the others with their own compilers.
 */

export interface LanguageComparison {
  id: string;
  label: string;
  headline: string;
  summary: string;
  ebeTitle: string;
  ebeCode: string;
  otherTitle: string;
  otherLang: 'rust' | 'c' | 'zig';
  otherCode: string;
  highlights: Array<{ title: string; detail: string }>;
}

export const LANGUAGE_COMPARISONS: LanguageComparison[] = [
  {
    id: 'rust',
    label: 'Coming from Rust',
    headline: 'The same syntax and Result, without lifetimes',
    summary:
      'Ebe keeps Rust’s expressions, enums, traits and Result with ?. It drops lifetimes, the borrow checker and macros, and a rebuild after an edit takes milliseconds. Both programs below load a JSON configuration file.',
    ebeTitle: 'Ebe: #[reflect] instead of derive, and ? picks the variant',
    ebeCode: `use core::{fs, io, json};

#[reflect]
struct Config { host: String, port: u16 }

enum BootError { Io(io::Error), Json(json::Error) }

fn load_config(path: str) -> Result<Config, BootError> {
    let raw = fs::read_to_string(path)?;   // an io::Error becomes BootError::Io
    let cfg: Config = json::from_str(raw.as_str())?;
    println("Loaded {}", cfg);             // every type can be printed with {}
    Ok(cfg)
}`,
    otherTitle: 'Rust: serde derives and From implementations',
    otherLang: 'rust',
    otherCode: `use std::{fs, io};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Config { host: String, port: u16 }

#[derive(Debug)]
enum BootError { Io(io::Error), Json(serde_json::Error) }
impl From<io::Error> for BootError { fn from(e: io::Error) -> Self { Self::Io(e) } }
impl From<serde_json::Error> for BootError { fn from(e: serde_json::Error) -> Self { Self::Json(e) } }

fn load_config(path: &str) -> Result<Config, BootError> {
    let raw = fs::read_to_string(path)?;
    let cfg: Config = serde_json::from_str(&raw)?;
    println!("Loaded {:?}", cfg);
    Ok(cfg)
}`,
    highlights: [
      {
        title: 'No lifetimes',
        detail: 'Values have one owner and move. Drop and defer run cleanup at a known point, and no lifetime annotations are written.',
      },
      {
        title: 'No macros',
        detail: 'Every type gets ==, hashing and {} formatting without a derive. With #[reflect], JSON and MCP can read the fields of a type.',
      },
      {
        title: 'Rebuilds in milliseconds',
        detail: 'On a 234,000-line project, ebe check takes 13 ms and a rebuild 78 ms after an edit. See the benchmarks for the Cargo figures.',
      },
      {
        title: 'A directory is a package',
        detail: 'The .ebe files in a directory share one namespace, so there is no mod.rs. A package can implement another package’s trait for another package’s type.',
      },
    ],
  },
  {
    id: 'c',
    label: 'Coming from C',
    headline: 'C’s ABI and libraries, with enums, Result and automatic cleanup',
    summary:
      'Ebe calls C functions directly and passes structs by value under the C ABI. A package lists its C sources in ebe.toml, and ebe build compiles them. Both programs below draw markers with raylib and write a log line.',
    ebeTitle: 'Ebe: the file closes when it goes out of scope',
    ebeCode: `use core::fs::File;
use core::io;
use core::io::Write;

#[copy]
struct Vector2 { x: f32, y: f32 }

#[copy]
struct Color { r: u8, g: u8, b: u8, a: u8 }

extern "C" {
    fn DrawCircleV(center: Vector2, radius: f32, color: Color);
}

fn draw_markers(points: [Vector2], color: Color) -> Result<(), io::Error> {
    let mut log = File::create("frame.log")?; // closed when \`log\` is dropped
    for p in points {
        unchecked { DrawCircleV(p, 6.0, color); }
    }
    log.write_str(format("drew {} markers\\n", points.len()).as_str())?;
    Ok(())
}`,
    otherTitle: 'C: every return path must close the file',
    otherLang: 'c',
    otherCode: `#include "raylib.h"
#include <stdio.h>

int draw_markers(const Vector2 *points, size_t count, Color color) {
    FILE *log = fopen("frame.log", "w");
    if (!log) return -1;
    for (size_t i = 0; i < count; i++) {
        DrawCircleV(points[i], 6.0f, color);
    }
    if (fprintf(log, "drew %zu markers\\n", count) < 0) {
        fclose(log); // every early return must close it
        return -1;
    }
    fclose(log);
    return 0;
}`,
    highlights: [
      {
        title: 'C sources in ebe.toml',
        detail: 'A package lists its C, Objective-C or Rust sources in ebe.toml, with settings per operating system. No CMake or build script is needed.',
      },
      {
        title: 'A debug allocator in development builds',
        detail: 'It reports double frees, buffer overruns, use after free and leaks, with a stack trace of where the memory was allocated.',
      },
      {
        title: 'Exhaustive match and Result',
        detail: 'A match must handle every variant, and errors are values the caller cannot ignore. Calls to C and raw pointers go inside unchecked blocks.',
      },
      {
        title: 'One binary for the tools',
        detail: 'The compiler, formatter, test runner with coverage, documentation generator, bundler and language server are all ebe.',
      },
    ],
  },
  {
    id: 'zig',
    label: 'Coming from Zig',
    headline: 'Fast builds and plain code, with traits and hot reload',
    summary:
      'Ebe shares Zig’s aim of simple code that compiles fast. It adds traits, generic functions with trait bounds, and dyn Trait for dynamic dispatch. Both programs below add up the areas of a list of shapes.',
    ebeTitle: 'Ebe: a trait and dynamic dispatch',
    ebeCode: `trait Shape {
    fn area(&self) -> f64;
}

struct Rect { w: f64, h: f64 }
struct Circle { r: f64 }

impl Shape for Rect {
    fn area(&self) -> f64 { self.w * self.h }
}

impl Shape for Circle {
    fn area(&self) -> f64 { 3.14159 * self.r * self.r }
}

fn total(shapes: &Vec<Box<dyn Shape>>) -> f64 {
    let mut sum = 0.0;
    for s in shapes.iter() { sum += s.area(); }
    sum
}

fn main() {
    let mut shapes: Vec<Box<dyn Shape>> = Vec::new();
    shapes.push(Box::new(Rect { w: 2.0, h: 3.0 }));
    shapes.push(Box::new(Circle { r: 1.0 }));
    println("total area {}", total(&shapes));
}`,
    otherTitle: 'Zig: a tagged union and a switch',
    otherLang: 'zig',
    otherCode: `const std = @import("std");

const Shape = union(enum) {
    rect: struct { w: f64, h: f64 },
    circle: struct { r: f64 },

    fn area(self: Shape) f64 {
        return switch (self) {
            .rect => |r| r.w * r.h,
            .circle => |c| 3.14159 * c.r * c.r,
        };
    }
};

fn total(shapes: []const Shape) f64 {
    var sum: f64 = 0;
    for (shapes) |s| sum += s.area();
    return sum;
}

pub fn main() void {
    const shapes = [_]Shape{
        .{ .rect = .{ .w = 2, .h = 3 } },
        .{ .circle = .{ .r = 1 } },
    };
    std.debug.print("total area {d}\\n", .{total(&shapes)});
}`,
    highlights: [
      {
        title: 'Traits',
        detail: 'Generic functions take trait bounds and are monomorphized. Traits can have default methods, associated types and operator methods.',
      },
      {
        title: 'Hot reload',
        detail: 'ebe watch --hot replaces edited functions in the running program. In a 168,000-line game a patch takes 100 to 120 ms.',
      },
      {
        title: 'One compiler process for terminal and editor',
        detail: 'ebe build and the language server share one compiler process per project. Hover and go to definition answer in 0.3 ms.',
      },
      {
        title: 'Six targets',
        detail: 'ebe bundle packages apps for macOS, Linux, Windows, the web, iOS and Android.',
      },
    ],
  },
];

export const DESIGN_PILLARS = [
  {
    kicker: 'Ownership',
    title: 'Cleanup at a known point, without lifetimes',
    body: 'Every value has one owner and moves unless its type is marked #[copy]. Drop runs when the owner goes out of scope, defer runs when a block ends, and no lifetimes are written.',
  },
  {
    kicker: 'Edit loop',
    title: 'Rebuilds in milliseconds, and hot reload',
    body: 'One compiler process per project keeps the result of each stage, for the command line and the editor alike. ebe watch --hot replaces edited functions in the running program.',
  },
  {
    kicker: 'Reflection',
    title: 'Field tables instead of macros',
    body: 'For a struct marked #[reflect], the compiler writes a read-only table of its fields. core::json and the MCP schemas in vendor/mcp are built on these tables.',
  },
  {
    kicker: 'Native code',
    title: 'C, Objective-C and Rust from ebe.toml',
    body: 'ebe build compiles the native libraries a package lists, with settings per operating system, and caches them. Structs are passed to C by value.',
  },
  {
    kicker: 'Backends',
    title: 'Cranelift for development, LLVM for release',
    body: 'Development builds use Cranelift, with debug information and the debug allocator. --release --backend llvm optimizes across files. Its programs take 1.03 to 2.7 times as long as Rust’s on six benchmarks.',
  },
  {
    kicker: 'Coding agents',
    title: 'Documentation that agents can read',
    body: 'Every guide and API page has a Markdown version, listed in llms.txt. ebe doc show prints an item’s documentation, and vendor/mcp lets an agent call into a running program.',
  },
];

export const TRADEOFFS = [
  {
    area: 'References',
    choice: 'No borrow checker',
    implication:
      'References (&T and &mut T) are never null and mutability is checked, and moves rule out double frees. Keeping a reference from outliving its value is up to you. The debug allocator in development builds catches use after free.',
  },
  {
    area: 'Metaprogramming',
    choice: 'No user macros',
    implication:
      'The built-in traits and #[reflect] cover formatting, comparison and serialization. Domain-specific languages and code generation at compile time are not possible.',
  },
  {
    area: 'Cross-compiling desktop programs',
    choice: 'Desktop programs build on their own system',
    implication:
      'The web, iOS and Android are cross-compiled with LLVM. A macOS, Linux or Windows program is built on that system: cross-compiling between them is not implemented.',
  },
  {
    area: 'Windows',
    choice: 'x86-64 only',
    implication:
      'Windows builds use clang and the Visual Studio Build Tools, with either backend. ARM64 Windows, CodeView debug information, hot reload and term::Pty are not available on Windows yet.',
  },
];
