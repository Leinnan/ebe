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
    '> Ebe is a small compiled systems programming language. It keeps Rust\'s surface syntax but has no lifetimes, no borrow checker and no macros: every value has one owner and moves, cleanup is deterministic (`Drop` and `defer`), failure is a `Result` handled with `?`, and generics are monomorphized. One `ebe` binary is the compiler (with Cranelift and LLVM backends), formatter, test runner, documentation generator and language server. They share one compiler process (a daemon) per project.',
    '',
    'Ebe looks like Rust but is not Rust, and Rust code does not compile as Ebe. Facts to get right:',
    '',
    '- A package is a directory under `src/`. All its `.ebe` files share one namespace without imports. There is no `mod`, there are no `crate::` or `super::` paths, and there are no `pub use` re-exports. Items and fields are private to their package unless they are `pub`.',
    '- Imports are per file: `use core::io;`, `use geometry::{Point, origin};`, `use geometry::Point as P;`. The standard library is `core`, not `std`. `Option`, `Result`, `Vec`, `String`, `Map`, `Some`, `None`, `Ok` and `Err` are always in scope.',
    '- There are no macros. Printing, formatting and assertions are built-in functions without `!`: `println("{} items", n)`, `format("{}-{}", a, b)`, `assert_eq(a, b)`, `panic("bad state {}", s)`.',
    '- There are no lifetimes and no borrow checker. `&T` and `&mut T` are never null and mutability is checked, but keeping a reference valid is the programmer\'s job. Raw pointers are `*T` and are used inside `unchecked { }`. There is no `unsafe`.',
    '- `#[copy]` makes a struct or enum copyable. There is no `#[derive]`. `==`, ordering, hashing and `{}` formatting are derived for every type, and `.clone()` for every type without a destructor. An impl of `Eq`, `Ord`, `Hash`, `Fmt` or `Clone` replaces what is derived.',
    '- Cleanup is `impl Drop for T` plus `defer expr;`, which runs when the block exits by any path.',
    '- Errors are `Result<T, E>` and `Option<T>` with `?`. `?` wraps an error automatically when the function\'s error type is an enum with exactly one variant that holds it. Otherwise use `.map_err(..)`. `main` may return `Result<(), E>`.',
    '- Generics are monomorphized and bounded by traits (`fn total<T: Shape>(items: &Vec<T>)`, `where` clauses). Traits have default bodies, supertraits, associated types and operator traits (`Add<Rhs>`). `dyn Trait` and `Box<dyn Trait>` give dynamic dispatch.',
    '- `str` is a borrowed UTF-8 string slice, copied by value, and string literals are `str`. `String` owns text. `[T]` and `[mut T]` are slices, `[T; N]` is an array and `Map<K, V>` is the hash map.',
    '- Closures capture by value. A closure type is written `|A, B| -> R`, and the `send` and `sync` closure types are for threads.',
    '- A project is a directory with `ebe.toml` and `src/main.ebe`. Dependencies are declared by path or Git URL in `[dependencies]`, and C sources in `[native]`. Tests are `#[test]` functions, which can also live in `*_test.ebe` files.',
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
    `- [Why Ebe](${absoluteUrl('/why-ebe/')}): the design goals, the same programs in Ebe and in Rust, C and Zig, and the trade-offs.`,
    `- [Install Ebe](${absoluteUrl('/install/')}): installers for macOS, Linux and Windows, building from source with LLVM, editors and the Agent Skill.`,
    `- [Benchmarks](${absoluteUrl('/benchmarks/')}): build and run times against Cargo and Rust.`,
    `- [Showcase](${absoluteUrl('/showcase/')}): renders from the ebegine 3D engine, WebAssembly demos, and example programs for games, networking, GUIs, scripting and MCP.`,
    `- [Playground](${absoluteUrl('/play/')}): type-checks and formats Ebe in the browser with the compiler's front end compiled to WebAssembly.`,
    ...guides.filter((meta) => meta.llms === 'optional').map(item),
    `- [All guides in one file](${absoluteUrl('/llms-full.txt')}): every guide above, in reading order.`,
    `- [API data](${absoluteUrl('/api/data/manifest.json')}): the JSON the API reference is made from: manifest.json, pkg/<package>.json for each package, and symbols.json, every documented name.`,
    `- [Symbols](${absoluteUrl('/api/data/symbols.json')}): every documented name as \`[name, qualified name, kind, id, flags]\`. A set bit 1 in flags marks a C binding.`,
    '',
  ];
  return new Response(lines.join('\n'), { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
