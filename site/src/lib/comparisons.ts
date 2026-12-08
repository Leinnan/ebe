/**
 * Side-by-side language comparisons and design trade-offs for `/why-ebe/`.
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
    headline: 'Keep the syntax, types, and Result — skip lifetimes and slow builds',
    summary:
      'If you love Rust’s expression grammar, algebraic enums, traits, and Result/?, but spend hours fighting borrow-checker edges or waiting on cargo rebuilds, Ebe feels immediately familiar and dramatically faster.',
    ebeTitle: 'Ebe — zero lifetimes, zero derive macros, automatic ? wrap',
    ebeCode: `use core::{fs, io, json};

#[reflect]
struct Config { host: String, port: u16 }

enum BootError { Io(io::Error), Json(json::Error) }

fn load_config(path: str) -> Result<Config, BootError> {
    let raw = fs::read_to_string(path)?;   // wraps io::Error -> BootError::Io
    let cfg: Config = json::from_str(raw.as_str())?;
    println("Loaded {}", cfg);             // {} formatting & == derived automatically
    Ok(cfg)
}`,
    otherTitle: 'Rust — serde proc macros, From impls, and slower incremental builds',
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
        title: 'No lifetimes, no borrow checker',
        detail: 'Single ownership, move checking, Drop, and defer give deterministic cleanup without lifetime annotations.',
      },
      {
        title: 'No macros or proc-macro compile tax',
        detail: 'Formatting, ==, hashing, and .clone() are structural defaults; #[reflect] writes read-only compiler tables for JSON and MCP.',
      },
      {
        title: '29× faster rebuilds · 123× faster checks',
        detail: 'A 234k-line project checks in 13 ms and rebuilds in 78 ms via one warm per-workspace daemon.',
      },
      {
        title: 'Directory = package',
        detail: 'Every .ebe file in a directory shares one namespace — no mod.rs boilerplate and no orphan rules on traits.',
      },
    ],
  },
  {
    id: 'c',
    label: 'Coming from C / C++',
    headline: 'Modern ergonomics and safe defaults with zero-friction C & ObjC builds',
    summary:
      'Drop C source files straight into ebe.toml, pass structs to C by value with full C ABI support, and get exhaustive enums, generics, Result/?, and a built-in debug allocator in one tool.',
    ebeTitle: 'Ebe — safe slices, defer cleanup, direct C ABI by-value calls',
    ebeCode: `extern "C" {
    fn DrawCircleV(center: Vector2, radius: f32, color: Color);
}

#[copy]
struct Vector2 { x: f32, y: f32 }

fn render_markers(points: [Vector2], accent: Color) -> Result<(), AppError> {
    let handle = open_trace("frame.log")?;
    defer handle.close();

    for p in points {
        unchecked { DrawCircleV(p, 6.0, accent); }
    }
    Ok(())
}`,
    otherTitle: 'C — manual headers, build scripts, raw pointers, goto cleanup',
    otherLang: 'c',
    otherCode: `#include "raylib.h"
#include <stdio.h>

int render_markers(const Vector2 *points, size_t count, Color accent) {
    FILE *handle = fopen("frame.log", "w");
    if (!handle) return -1;

    for (size_t i = 0; i < count; i++) {
        DrawCircleV(points[i], 6.0f, accent);
    }
    fclose(handle); // easy to miss on early return paths
    return 0;
}`,
    highlights: [
      {
        title: 'No CMake or build.rs needed',
        detail: 'Declare C, C++, Objective-C, or Cargo sources directly in [native] inside ebe.toml with cached static archives.',
      },
      {
        title: 'Debug allocator in every dev build',
        detail: 'Catches double-free, buffer overruns, use-after-free, and leaks automatically with source backtraces.',
      },
      {
        title: 'Exhaustive match & Result<T, E>',
        detail: 'No forgotten error codes or silent switch fallthrough; unchecked { } clearly isolates raw pointer and C calls.',
      },
      {
        title: 'Batteries-included toolchain',
        detail: 'Compiler, formatter, parallel test runner with coverage, doc generator, bundler, and LSP in one binary.',
      },
    ],
  },
  {
    id: 'odin',
    label: 'Coming from Odin / Zig',
    headline: 'Odin’s clarity and build speed, paired with traits, Result/?, and hot patching',
    summary:
      'Ebe shares Odin and Zig’s belief that systems programming should stay simple, fast to compile, and joyful — while offering monomorphised trait-bounded generics, dyn Trait, a shared CLI+LSP daemon, and live function hot-patching.',
    ebeTitle: 'Ebe — traits, dyn dispatch, live state preservation, sub-ms LSP',
    ebeCode: `use core::hot;

trait Step {
    fn update(&mut self, dt: f32);
}

#[reflect]
struct WorldState { tick: u64, score: i32 }

fn run_loop(mut state: WorldState, systems: &mut Vec<Box<dyn Step>>) {
    loop {
        hot::keep("state", &mut state);    // survives full restarts via #[reflect]
        if hot::poll() { println("hot-patched live!"); }
        for s in systems.iter_mut() { s.update(1.0 / 60.0); }
        state.tick += 1;
    }
}`,
    otherTitle: 'Zig — comptime polymorphism & explicit allocator threading',
    otherLang: 'zig',
    otherCode: `const std = @import("std");

pub fn runLoop(allocator: std.mem.Allocator, items: []i32) !void {
    var list = std.ArrayList(i32).init(allocator);
    defer list.deinit();

    for (items) |item| {
        try list.append(item * 2);
    }
    std.debug.print("count = {}\\n", .{list.items.len});
}`,
    highlights: [
      {
        title: 'First-class traits & dynamic dispatch',
        detail: 'Monomorphised generics with bounds, default methods, associated types, operator traits, and Box<dyn Trait>.',
      },
      {
        title: 'Built-in live hot-reloading',
        detail: 'ebe watch --hot patches edited function slots inside a running process in ~48 ms without restarting the window.',
      },
      {
        title: 'Shared CLI & LSP daemon',
        detail: 'Your editor and terminal never duplicate work; hover, go-to-definition, and completions respond in 0.3 ms.',
      },
      {
        title: '6 targets out of the box',
        detail: 'One ebe bundle command packages macOS, Linux, Windows, browser WebGPU/WASM, iOS, and Android apps.',
      },
    ],
  },
];

export const DESIGN_PILLARS = [
  {
    kicker: '01 · Ownership',
    title: 'Deterministic cleanup, zero lifetime syntax',
    body: 'Every value has one owner and moves by default unless marked #[copy]. Drop runs predictably, defer handles scope cleanup, and you never annotate a single lifetime.',
  },
  {
    kicker: '02 · Feedback Loop',
    title: 'Sub-100ms rebuilds & live hot patching',
    body: 'One per-workspace daemon keeps a blake3-fingerprinted redb stage cache warm across CLI commands and LSP edits, and patches running binaries via ebe watch --hot.',
  },
  {
    kicker: '03 · Zero-Runtime Reflection',
    title: 'Reflection tables instead of proc macros',
    body: 'Annotate a struct with #[reflect] and the compiler emits read-only type tables. core::json and vendor/mcp JSON Schemas are built on nothing else.',
  },
  {
    kicker: '04 · Native Interop',
    title: 'C, C++, ObjC & Rust inside ebe.toml',
    body: 'Compile native C/ObjC/Rust libraries directly into cached archives with per-OS overrides and full C ABI by-value struct passing.',
  },
  {
    kicker: '05 · Dual Backends',
    title: 'Cranelift for dev speed, LLVM O3 for shipping',
    body: 'Iterate with Cranelift + DWARF debug info + debug allocator, then pass --release --backend llvm for cross-file inlined native speed near Rust.',
  },
  {
    kicker: '06 · AI-Native Tooling',
    title: 'Exact offline & online docs for coding agents',
    body: 'Every guide and API page ships a .md twin, llms.txt, Agent Skill discovery, ebe doc show, and vendor/mcp so agents write real Ebe instead of hallucinating Rust.',
  },
];

export const HONEST_TRADEOFFS = [
  {
    area: 'Memory safety of references',
    choice: 'No borrow checker or lifetime tracking',
    implication:
      'References (&T, &mut T) are non-null and mutability-checked, and moves prevent double-free, but keeping a reference from outliving its target is the programmer’s responsibility. Dev builds include a debug allocator to catch bugs early.',
  },
  {
    area: 'Metaprogramming',
    choice: 'Structural defaults + #[reflect], no user macros',
    implication:
      'Compile times stay fast and code stays readable, but DSLs and arbitrary compile-time code generation are intentionally omitted.',
  },
  {
    area: 'Desktop cross-compilation',
    choice: 'Native host builds + Web / iOS / Android targets',
    implication:
      'Browser (wasm32-emscripten), iOS, and Android cross-targets work today with the LLVM-enabled compiler; cross-compiling macOS↔Linux↔Windows desktop binaries is not yet implemented.',
  },
  {
    area: 'Windows specifics',
    choice: 'x86-64 Windows supported (Cranelift + LLVM)',
    implication:
      'Windows builds, tests, and runs cleanly via clang + VS Build Tools. ARM64 Windows, CodeView debug info, hot-patching, and term::Pty on Windows are still on the roadmap.',
  },
];
