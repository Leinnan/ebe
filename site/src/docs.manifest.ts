/**
 * The one list of guides the site publishes. Everything else derives from it: the content
 * collection's files (`content.config.ts`), the pages and their markdown twins, the links the
 * remark plugin rewrites, the sidebar, llms.txt and llms-full.txt.
 *
 * The order here is the reading order: previous/next links and llms-full.txt follow it.
 */

export type DocSection = 'Start Here' | 'Language & Interop' | 'Internals & Tooling' | 'Project';

export interface DocEntryMeta {
  /** The page's path under `/docs/`: `language/ownership` is `/docs/language/ownership/`. */
  slug: string;
  /** The source file, relative to the repository root. */
  sourcePath: string;
  section: DocSection;
  title: string;
  navTitle: string;
  description: string;
  /** The page this one belongs under in the sidebar (the language reference's chapters). */
  parent?: string;
  /** Where llms.txt lists it: `guide` pages are also concatenated into llms-full.txt. */
  llms: 'guide' | 'optional';
}

export interface RepoReferenceLink {
  title: string;
  description: string;
  repoPath: string;
}

export const DOC_SECTIONS: DocSection[] = [
  'Start Here',
  'Language & Interop',
  'Internals & Tooling',
  'Project',
];

const LANGUAGE_CHAPTERS: Array<Pick<DocEntryMeta, 'slug' | 'title' | 'navTitle' | 'description'>> = [
  {
    slug: 'packages',
    title: 'Projects and packages',
    navTitle: 'Projects & packages',
    description:
      'A package is a directory: imports with `use`, visibility, path dependencies and C sources in a package.',
  },
  {
    slug: 'basics',
    title: 'Types, variables and control flow',
    navTitle: 'Types & control flow',
    description:
      'The built-in types, `let`, functions and `main`, constants, loops, statics, slices, and `include_str` / `include_bytes`.',
  },
  {
    slug: 'structs-enums-closures',
    title: 'Structs, enums, tuples and closures',
    navTitle: 'Structs, enums & closures',
    description:
      'Structs, enums and exhaustive `match`, patterns, `let ... else`, tuples, and closures that capture by value.',
  },
  {
    slug: 'ownership',
    title: 'Ownership, references and cleanup',
    navTitle: 'Ownership & cleanup',
    description:
      'One owner per value, moves and `#[copy]`, references without lifetimes, raw pointers and `unchecked`, `Drop`, `defer` and temporaries.',
  },
  {
    slug: 'errors',
    title: 'Errors: Result, Option and ?',
    navTitle: 'Errors & ?',
    description:
      '`Result` and `Option`, `?` and the automatic wrapping of errors, and a `main` that returns a `Result`.',
  },
  {
    slug: 'generics-and-traits',
    title: 'Generics and traits',
    navTitle: 'Generics & traits',
    description:
      'Monomorphised generics and bounds, traits with bodies, supertraits and associated types, operators, iterators, trait objects, `Box` and `Deref`.',
  },
  {
    slug: 'equality-and-formatting',
    title: 'Equality, ordering, hashing, formatting',
    navTitle: 'Equality & formatting',
    description:
      'What every type gets without an impl, format strings and placeholders, assertions, panics and `#[track_caller]`.',
  },
  {
    slug: 'reflection',
    title: 'Reflection',
    navTitle: 'Reflection & JSON',
    description:
      '`#[reflect]` types, `type_info`, values read and built through `core::reflect`, and `core::json`.',
  },
  {
    slug: 'threads',
    title: 'Threads',
    navTitle: 'Threads',
    description:
      '`core::thread`, `Send` and `Sync`, closures that cross threads, `Arc`, locks, channels, pools and atomics.',
  },
  {
    slug: 'tests-and-docs',
    title: 'Tests, documentation and warnings',
    navTitle: 'Tests & docs',
    description:
      "`#[test]` and `_test.ebe` files, `ebe test`, doc comments, `ebe doc` and examples run as tests, and the compiler's warnings.",
  },
  {
    slug: 'core-library',
    title: 'The core library',
    navTitle: 'Core library',
    description:
      'Collections, text, I/O, files, time, processes, command-line arguments, terminals, signals, paths, networking, HTTP, WebSocket and TLS.',
  },
  {
    slug: 'calling-c',
    title: 'Calling C',
    navTitle: 'Calling C',
    description:
      '`extern "C"` blocks, structs by value, C calling Ebe, closures as callbacks, `#[cfg]` and variadic functions.',
  },
  {
    slug: 'formatting-and-limits',
    title: 'Formatting and current limits',
    navTitle: 'Formatting & limits',
    description: 'What `ebe fmt` does, and what the language does not do yet.',
  },
];

export const USER_DOCS: DocEntryMeta[] = [
  {
    slug: 'getting-started',
    sourcePath: 'docs/getting-started.md',
    section: 'Start Here',
    title: 'Getting Started',
    navTitle: 'Getting Started',
    description:
      'Install the Ebe compiler from source, create your first project with `ebe new`, and explore the CLI commands.',
    llms: 'guide',
  },
  {
    slug: 'language',
    sourcePath: 'docs/language/README.md',
    section: 'Language & Interop',
    title: 'Language Reference',
    navTitle: 'Language Reference',
    description:
      'Types, packages, ownership and moves, `drop` and `defer`, `Result` with `?`, monomorphised generics, traits, threads, `core/`, and calling C, in thirteen chapters.',
    llms: 'guide',
  },
  ...LANGUAGE_CHAPTERS.map(
    (chapter): DocEntryMeta => ({
      ...chapter,
      slug: `language/${chapter.slug}`,
      sourcePath: `docs/language/${chapter.slug}.md`,
      section: 'Language & Interop',
      parent: 'language',
      llms: 'guide',
    }),
  ),
  {
    slug: 'packages-and-native',
    sourcePath: 'docs/packages-and-native.md',
    section: 'Language & Interop',
    title: 'Packages, Dependencies & Native C',
    navTitle: 'Packages & Native C',
    description:
      'Directory-per-package scoping, `[dependencies]` path packages, `[native]` C/Objective-C static archive caching, C ABI structs, and `vendor/raylib`.',
    llms: 'guide',
  },
  {
    slug: 'mobile',
    sourcePath: 'docs/mobile.md',
    section: 'Language & Interop',
    title: 'Building for iPhone and Android',
    navTitle: 'iPhone & Android',
    description:
      '`--target ios`, `ios-sim` and `android`: what it takes, plain programs and apps, running in the simulator and on devices, signing for an iPhone, Xcode and Gradle projects, and `#[cfg]` for phones.',
    llms: 'guide',
  },
  {
    slug: 'porting-from-rust-bevy',
    sourcePath: 'docs/porting-from-rust-bevy.md',
    section: 'Language & Interop',
    title: 'Porting a game from Rust and Bevy',
    navTitle: 'Porting from Bevy',
    description:
      'Hand-porting a Bevy and Avian game onto raylib, engine3d and Box3D: what replaces what, crates as packages, the ECS as structs and ordered calls, math, physics, shaders, assets and input.',
    llms: 'guide',
  },
  {
    slug: 'ebegine',
    sourcePath: 'docs/ebegine.md',
    section: 'Language & Interop',
    title: 'Moving a game to ebegine',
    navTitle: 'Moving to ebegine',
    description:
      'What replaces raylib, gamekit, engine3d and canvas in a game that moves to ebegine, the engine on WebGPU and SDL3: passes, draw lists, WGSL kinds of material, light, post-processing and the browser.',
    llms: 'guide',
  },
  {
    slug: 'daemon-and-architecture',
    sourcePath: 'docs/daemon-and-architecture.md',
    section: 'Internals & Tooling',
    title: 'Daemon, Stage Cache & Architecture',
    navTitle: 'Daemon & Architecture',
    description:
      'The 8-stage incremental pipeline, per-workspace Unix-socket daemon, `blake3`-fingerprinted `redb` cache, Cranelift backend, and crate layout.',
    llms: 'guide',
  },
  {
    slug: 'distribution',
    sourcePath: 'docs/distribution.md',
    section: 'Internals & Tooling',
    title: 'Distribution: Nightlies, Releases & Installs',
    navTitle: 'Distribution',
    description:
      'Nightly and stable channels, what an install holds, how vendor packages are found, making a nightly with `cargo xtask`, the static LLVM toolchain, and licences.',
    llms: 'guide',
  },
  {
    slug: 'editor-setup',
    sourcePath: 'docs/editor-setup.md',
    section: 'Internals & Tooling',
    title: 'Editor & LSP Setup',
    navTitle: 'Editor & LSP Setup',
    description:
      'Install the Zed or VS Code extension, wire any LSP editor to `ebe lsp`, and format sources with `ebe fmt`.',
    llms: 'guide',
  },
  {
    slug: 'agents',
    sourcePath: 'docs/agents.md',
    section: 'Internals & Tooling',
    title: 'Use Ebe with your coding agent',
    navTitle: 'Coding agents',
    description:
      'The Ebe Agent Skill and how to install it, `ebe doc show` and Markdown docs offline, `AGENTS.md` from `ebe new`, and llms.txt.',
    llms: 'guide',
  },
  {
    slug: 'benchmarks',
    sourcePath: 'docs/benchmarks.md',
    section: 'Internals & Tooling',
    title: 'Benchmarks',
    navTitle: 'Benchmarks',
    description:
      'How long `ebe build` and `ebe check` take next to `cargo` on the same projects written in Rust, where the time goes, and how fast the compiled programs run next to Rust.',
    llms: 'optional',
  },
  {
    slug: 'changelog',
    sourcePath: 'CHANGELOG.md',
    section: 'Project',
    title: 'Changelog',
    navTitle: 'Changelog',
    description:
      'What changed in Ebe, newest first: the language, the core library, the tools and the vendored packages.',
    llms: 'optional',
  },
];

/**
 * Source files that moved, and the page whose chapters now hold their sections: links to
 * `docs/language.md#statics` (the single-page reference) go to the chapter with `#statics`.
 */
export const MOVED_SOURCES: Record<string, string> = {
  'docs/language.md': 'language',
};

export const REPO_REFERENCES: RepoReferenceLink[] = [
  {
    title: 'Core Standard Library',
    description: 'Vec, String, Map, Option, Result, formatting, math, and I/O written in readable Ebe.',
    repoPath: 'core',
  },
  {
    title: 'Inventory Example',
    description: 'Multi-package program demonstrating structs, enums, `?` wrapping, `drop`, and `defer`.',
    repoPath: 'examples/inventory',
  },
  {
    title: 'Vendored Raylib 6.2',
    description: 'Real-world `[native]` C/ObjC package compiling raylib from source with C ABI structs.',
    repoPath: 'vendor/raylib/ebe.toml',
  },
  {
    title: 'Brand & Mascot Kit',
    description: 'Alpine Ibex mascot artwork, geometric SVG icons, pipeline diagrams, and color tokens.',
    repoPath: 'assets/README.md',
  },
];

export function getDocMeta(slug: string): DocEntryMeta | undefined {
  return USER_DOCS.find((doc) => doc.slug === slug);
}

export function getDocBySourcePath(sourcePath: string): DocEntryMeta | undefined {
  return USER_DOCS.find((doc) => doc.sourcePath === sourcePath);
}

/** The pages listed under `slug` in the sidebar, in order. */
export function getChildDocs(slug: string): DocEntryMeta[] {
  return USER_DOCS.filter((doc) => doc.parent === slug);
}

/** The pages of a section that are not listed under another page. */
export function getTopLevelDocs(section?: DocSection): DocEntryMeta[] {
  return USER_DOCS.filter((doc) => !doc.parent && (section === undefined || doc.section === section));
}

/** The page's path under the base: `/docs/language/ownership/`. */
export function docPath(slug: string): string {
  return `/docs/${slug}/`;
}

/** The markdown twin's path under the base: the page's path without its slash, plus `.md`. */
export function docMarkdownPath(slug: string): string {
  return `/docs/${slug}.md`;
}

export function getAdjacentDocs(slug: string): {
  prev?: DocEntryMeta;
  next?: DocEntryMeta;
} {
  const index = USER_DOCS.findIndex((doc) => doc.slug === slug);
  if (index === -1) return {};
  return {
    prev: index > 0 ? USER_DOCS[index - 1] : undefined,
    next: index < USER_DOCS.length - 1 ? USER_DOCS[index + 1] : undefined,
  };
}
