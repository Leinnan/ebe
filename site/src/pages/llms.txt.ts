/**
 * llms.txt (https://llmstxt.org): what Ebe is, the facts that keep a model from writing Rust
 * instead, and where every guide's markdown is.
 */
import fs from 'node:fs';
import path from 'node:path';
import type { APIRoute } from 'astro';
import { docMarkdownPath, type DocEntryMeta } from '../docs.manifest';
import { apiMarkdownPath, loadApi } from '../lib/api';
import { firstSentence } from '../lib/api-render';
import { loadGuides } from '../lib/guides';
import { absoluteUrl } from '../lib/url';

function item(meta: DocEntryMeta): string {
  return `- [${meta.title}](${absoluteUrl(docMarkdownPath(meta.slug))}): ${meta.description}`;
}

export const GET: APIRoute = async () => {
  const guides = (await loadGuides()).map((guide) => guide.meta);
  const corePackages = loadApi().manifest.packages.filter((pkg) => pkg.library === 'core');
  const hasSkill = fs.existsSync(path.join(process.env.EBE_REPO_ROOT ?? '..', 'skills', 'ebe', 'SKILL.md'));
  const lines = [
    '# Ebe',
    '',
    '> Ebe is a small compiled systems programming language. It keeps Rust\'s surface syntax but has no lifetimes, no borrow checker and no macros: every value has one owner and moves, cleanup is deterministic (`Drop` and `defer`), failure is a `Result` handled with `?`, and generics are monomorphised. One `ebe` binary is the compiler (Cranelift or LLVM backends), formatter, test runner, documentation generator and language server, all served by one compiler daemon per workspace.',
    '',
    'Ebe looks like Rust but is not Rust, and Rust code does not compile as Ebe. Facts to get right:',
    '',
    '- A package is a directory under `src/`: all its `.ebe` files share one namespace without imports. There is no `mod`, no `crate::`/`super::` paths and no `pub use` re-exports. Items and fields are private to their package unless `pub`.',
    '- Imports are per file: `use core::io;`, `use geometry::{Point, origin};`, `use geometry::Point as P;`. The standard library is `core` (not `std`); `Option`, `Result`, `Vec`, `String`, `Map`, `Some`, `None`, `Ok` and `Err` are always in scope.',
    '- There are no macros. Printing, formatting and assertions are built-in functions without `!`: `println("{} items", n)`, `format("{}-{}", a, b)`, `assert_eq(a, b)`, `panic("bad state {}", s)`.',
    '- No lifetimes and no borrow checker: `&T` and `&mut T` are never null and mutability is checked, but keeping a reference valid is the programmer\'s job. Raw pointers are `*T` and are used inside `unchecked { }` (there is no `unsafe`).',
    '- `#[copy]` makes a struct or enum copyable; there is no `#[derive]`. `==`, ordering, hashing and `{}` formatting are derived for every type, and `.clone()` for every type without a destructor; an impl of `Eq`, `Ord`, `Hash`, `Fmt` or `Clone` replaces what is derived.',
    '- Cleanup is `impl Drop for T` plus `defer expr;`, which runs when the block exits by any path.',
    '- Errors are `Result<T, E>` and `Option<T>` with `?`. `?` wraps an error automatically when the function\'s error type is an enum with exactly one variant holding it; otherwise use `.map_err(..)`. `main` may return `Result<(), E>`.',
    '- Generics are monomorphised and bounded by traits (`fn total<T: Shape>(items: &Vec<T>)`, `where` clauses). Traits have default bodies, supertraits, associated types and operator traits (`Add<Rhs>`); `dyn Trait` and `Box<dyn Trait>` give dynamic dispatch.',
    '- `str` is a borrowed UTF-8 view copied by value and string literals are `str`; `String` owns text. `[T]` and `[mut T]` are views; `[T; N]` is an array; `Map<K, V>` is the hash map.',
    '- Closures capture by value; their type is written `|A, B| -> R`, with `send` and `sync` closure types for threads.',
    '- A project is a directory with `ebe.toml` and `src/main.ebe`; dependencies are declared by path or git in `[dependencies]`, and C sources in `[native]`. Tests are `#[test]` functions, also in `*_test.ebe` files.',
    '- Commands: `ebe new <name>`, `ebe build`, `ebe run`, `ebe check` (`--format json` for tools), `ebe test`, `ebe fmt`, `ebe doc`. Code blocks in these docs are tagged `ebe`.',
    '',
    '## Guides',
    '',
    ...guides.filter((meta) => meta.llms === 'guide').map(item),
    '',
    '## API reference',
    '',
    `- [API index for models](${absoluteUrl('/api/llms.txt')}): every package of the core library and of the vendored libraries, with its markdown.`,
    `- [Packages](${absoluteUrl('/api.md')}): the catalog of packages by category, as markdown.`,
    ...corePackages.map(
      (pkg) => `- [${pkg.name}](${absoluteUrl(apiMarkdownPath(pkg.id))}): ${firstSentence(pkg.summary)}`,
    ),
    '',
    ...(hasSkill
      ? [
          '## Agent Skill',
          '',
          `- [Ebe skill](${absoluteUrl('/skills/ebe/SKILL.md')}): an Agent Skill (SKILL.md) for coding agents: how Ebe differs from Rust, the commands to run, and where to look things up. Install it as described in the coding-agents guide above.`,
          '',
        ]
      : []),
    '## Optional',
    '',
    `- [Why Ebe](${absoluteUrl('/why-ebe/')}): design philosophy, side-by-side comparisons with Rust, C/C++, and Odin/Zig, and explicit trade-offs.`,
    `- [Install Ebe](${absoluteUrl('/install/')}): release installers for macOS, Linux, and Windows, LLVM 22 setup, editors, and agent skill installation.`,
    `- [Benchmarks explorer](${absoluteUrl('/benchmarks/')}): compile-time and runtime measurements against Cargo and Rust.`,
    `- [Showcase](${absoluteUrl('/showcase/')}): ebegine WebGPU 3D renders, playable WebAssembly demos, and runnable examples across games, P2P QUIC, GUIs, scripting, and MCP.`,
    `- [Playground](${absoluteUrl('/play/')}): interactive browser playground running ebe-syntax, ebe-fmt, ebe-sema, and ebe-mir in WebAssembly.`,
    ...guides.filter((meta) => meta.llms === 'optional').map(item),
    `- [All guides in one file](${absoluteUrl('/llms-full.txt')}): every guide above, in reading order.`,
    `- [API data](${absoluteUrl('/api/data/manifest.json')}): the JSON the API reference is made from: manifest.json, pkg/<package>.json for each package, and symbols.json, every documented name.`,
    `- [Symbols](${absoluteUrl('/api/data/symbols.json')}): every documented name as [name, qualified name, kind, id, flags]; flags & 1 marks C bindings.`,
    '',
  ];
  return new Response(lines.join('\n'), { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
