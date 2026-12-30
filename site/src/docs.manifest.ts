/**
 * The one list of guides the site publishes. Everything else derives from it: the content
 * collection's files (`content.config.ts`), the pages and their markdown twins, the links the
 * remark plugin rewrites, the sidebar, llms.txt and llms-full.txt.
 *
 * The order here is the reading order: previous/next links and llms-full.txt follow it.
 */

export type DocSection = 'Start here' | 'Language and native code' | 'Tools and internals' | 'Project';

export interface DocEntryMeta {
  /** The page's path under `/docs/`: `language/ownership` is `/docs/language/ownership/`. */
  slug: string;
  /** The source file, relative to the repository root. */
  sourcePath: string;
  section: DocSection;
  title: string;
  navTitle: string;
  description: string;
  /** The page this one belongs under in the sidebar, such as a chapter of the language reference. */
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
  'Start here',
  'Language and native code',
  'Tools and internals',
  'Project',
];

const LANGUAGE_CHAPTERS: Array<Pick<DocEntryMeta, 'slug' | 'title' | 'navTitle' | 'description'>> = [
  {
    slug: 'packages',
    title: 'Projects and packages',
    navTitle: 'Projects and packages',
    description:
      'How a directory becomes a package, imports with `use`, visibility, path dependencies, and C sources in a package.',
  },
  {
    slug: 'basics',
    title: 'Types, variables and control flow',
    navTitle: 'Types and control flow',
    description:
      'The built-in types, `let`, functions and `main`, constants, loops, statics, slices, and `include_str` and `include_bytes`.',
  },
  {
    slug: 'structs-enums-closures',
    title: 'Structs, enums, tuples and closures',
    navTitle: 'Structs, enums and closures',
    description:
      'Structs, enums and exhaustive `match`, patterns, `let ... else`, tuples, attributes, and closures that capture by value.',
  },
  {
    slug: 'ownership',
    title: 'Ownership, references and cleanup',
    navTitle: 'Ownership and cleanup',
    description:
      'One owner per value, moves and `#[copy]`, references without lifetimes, raw pointers and `unchecked`, `Drop`, `defer` and temporaries.',
  },
  {
    slug: 'debugging-memory',
    title: 'Debugging memory',
    navTitle: 'Debugging memory',
    description:
      'The debug allocator, guard pages and leak reports that find memory errors in unchecked code during development builds.',
  },
  {
    slug: 'errors',
    title: 'Errors, panics and assertions',
    navTitle: 'Errors and panics',
    description:
      '`Option` and `Result`, the `?` operator and how it wraps errors, the return types of `main`, `#[must_use]`, panics, assertions and `#[track_caller]`.',
  },
  {
    slug: 'generics-and-traits',
    title: 'Generics and traits',
    navTitle: 'Generics and traits',
    description:
      'Monomorphized generics and bounds, traits with default methods, supertraits and associated types, operators, iterators, trait objects, `Box` and `Deref`.',
  },
  {
    slug: 'equality-and-formatting',
    title: 'Equality, ordering, hashing and formatting',
    navTitle: 'Equality and formatting',
    description:
      'The comparison, hashing and formatting every type gets without an impl, format strings and placeholder options, and how floats print.',
  },
  {
    slug: 'reflection',
    title: 'Reflection',
    navTitle: 'Reflection',
    description:
      '`#[reflect]` types, `type_info`, custom attributes, and reading and building values through `core::reflect`.',
  },
  {
    slug: 'data-formats',
    title: 'Data formats',
    navTitle: 'Data formats',
    description:
      'JSON, RON, TOML, CSV and MessagePack for any `#[reflect]` type, and the attributes the formats share.',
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
    navTitle: 'Tests and docs',
    description:
      "`#[test]` functions and `_test.ebe` files, `ebe test`, doc comments, `ebe doc`, examples run as tests, and the compiler's warnings.",
  },
  {
    slug: 'core-library',
    title: 'The core library',
    navTitle: 'Core library',
    description:
      'An index of the core library by task: collections, text, numbers, files, processes, terminals, threads, networking, HTTP and WebSocket.',
  },
  {
    slug: 'calling-c',
    title: 'Calling C',
    navTitle: 'Calling C',
    description:
      '`extern "C"` blocks, structs by value, C calling Ebe, closures as callbacks, `#[cfg]` and variadic functions.',
  },
  {
    slug: 'memory-layout',
    title: 'Memory layout',
    navTitle: 'Memory layout',
    description:
      'How many bytes a type takes and where its fields are, `ebe inspect layout`, the padding the compiler warns about, `#[keep_order]` and size budgets.',
  },
  {
    slug: 'formatting-and-limits',
    title: 'Formatting and current limits',
    navTitle: 'Formatting and limits',
    description: 'The rules `ebe fmt` applies, and the features the language does not have yet.',
  },
];

export const USER_DOCS: DocEntryMeta[] = [
  {
    slug: 'getting-started',
    sourcePath: 'docs/getting-started.md',
    section: 'Start here',
    title: 'Getting started',
    navTitle: 'Getting started',
    description:
      'Install Ebe, create a project with `ebe new`, run it with hot reload, and the commands of the `ebe` binary.',
    llms: 'guide',
  },
  {
    slug: 'language',
    sourcePath: 'docs/language/README.md',
    section: 'Language and native code',
    title: 'Language reference',
    navTitle: 'Language reference',
    description:
      'Packages, types, ownership and cleanup, errors, generics and traits, reflection, threads, the core library, calling C and memory layout.',
    llms: 'guide',
  },
  ...LANGUAGE_CHAPTERS.map(
    (chapter): DocEntryMeta => ({
      ...chapter,
      slug: `language/${chapter.slug}`,
      sourcePath: `docs/language/${chapter.slug}.md`,
      section: 'Language and native code',
      parent: 'language',
      llms: 'guide',
    }),
  ),
  {
    slug: 'packages-and-native',
    sourcePath: 'docs/packages-and-native.md',
    section: 'Language and native code',
    title: 'Packages, dependencies and native C',
    navTitle: 'Packages and native code',
    description:
      'How a project is organized, uses other code, ships as an app, and builds C, C++, Objective-C and Rust libraries from `ebe.toml`.',
    llms: 'guide',
  },
  {
    slug: 'packages-and-native/layout',
    sourcePath: 'docs/packages-and-native/layout.md',
    section: 'Language and native code',
    title: 'Project layout',
    navTitle: 'Project layout',
    description:
      "How a project's files are arranged, and how one project builds several programs (`[bin]`), examples (`[example]`) and shared libraries (`[lib]`).",
    parent: 'packages-and-native',
    llms: 'guide',
  },
  {
    slug: 'packages-and-native/dependencies',
    sourcePath: 'docs/packages-and-native/dependencies.md',
    section: 'Language and native code',
    title: 'Dependencies, features and profiles',
    navTitle: 'Dependencies',
    description:
      'Path, vendor and Git dependencies, `ebe.lock`, dev-dependencies, `[features]`, and per-package optimization and checks with `[profile]`.',
    parent: 'packages-and-native',
    llms: 'guide',
  },
  {
    slug: 'packages-and-native/shipping',
    sourcePath: 'docs/packages-and-native/shipping.md',
    section: 'Language and native code',
    title: 'Shipping a program',
    navTitle: 'Shipping',
    description:
      '`[metadata]`, icons, `ebe bundle` for each system, iPhone signing, Android packages, Xcode and Gradle projects, and browser builds.',
    parent: 'packages-and-native',
    llms: 'guide',
  },
  {
    slug: 'packages-and-native/native',
    sourcePath: 'docs/packages-and-native/native.md',
    section: 'Language and native code',
    title: 'Native code',
    navTitle: 'Native code',
    description:
      '`[native]` C, C++ and Objective-C, `pkg-config`, Rust through `[native.cargo]`, link arguments, cached libraries, structs by value, and examples from the vendored libraries.',
    parent: 'packages-and-native',
    llms: 'guide',
  },
  {
    slug: 'mobile',
    sourcePath: 'docs/mobile.md',
    section: 'Language and native code',
    title: 'Building for iPhone and Android',
    navTitle: 'iPhone and Android',
    description:
      'Building with `--target ios`, `ios-sim` and `android`: requirements, apps, running on simulators and devices, signing, Xcode and Gradle projects, and `#[cfg]` for phones.',
    llms: 'guide',
  },
  {
    slug: 'shellcore',
    sourcePath: 'docs/shellcore.md',
    section: 'Language and native code',
    title: 'Shared app cores with shellcore',
    navTitle: 'Shared app cores',
    description:
      'Sharing one pure Ebe app core across Swift, Kotlin, and C# native shells with `vendor/shellcore`: C ABI, MessagePack, keyed view deltas, middleware, panic recovery, replay, and bindgen.',
    llms: 'guide',
  },
  {
    slug: 'porting-from-rust-bevy',
    sourcePath: 'docs/porting-from-rust-bevy.md',
    section: 'Language and native code',
    title: 'Porting a game from Rust and Bevy',
    navTitle: 'Porting from Bevy',
    description:
      'Porting a Bevy and Avian game by hand to ebegine and Box3D: the Ebe replacements for each crate, the ECS, math, physics, shaders, assets and input.',
    llms: 'guide',
  },
  {
    slug: 'ebegine',
    sourcePath: 'docs/ebegine.md',
    section: 'Language and native code',
    title: 'Moving a game to ebegine',
    navTitle: 'Moving to ebegine',
    description:
      'Moving a game from raylib or from the removed gamekit and engine3d packages to ebegine, the engine on WebGPU and SDL3: render passes, draw lists, WGSL materials, lighting, post-processing and the browser.',
    llms: 'guide',
  },
  {
    slug: 'daemon-and-architecture',
    sourcePath: 'docs/daemon-and-architecture.md',
    section: 'Tools and internals',
    title: 'Daemon, stage cache and architecture',
    navTitle: 'Daemon',
    description:
      'The compiler process (the daemon) and how to manage it, how the editor picks a target, build progress, and the environment variables that change a build.',
    llms: 'guide',
  },
  {
    slug: 'daemon-and-architecture/internals',
    sourcePath: 'docs/daemon-and-architecture/internals.md',
    section: 'Tools and internals',
    title: 'Compiler internals',
    navTitle: 'Compiler internals',
    description:
      'The pipeline stages, cache keys, the machine-wide cache, build speed, linking, hot reload, the crate layout and the test suite.',
    parent: 'daemon-and-architecture',
    llms: 'guide',
  },
  {
    slug: 'daemon-and-architecture/inspect',
    sourcePath: 'docs/daemon-and-architecture/inspect.md',
    section: 'Tools and internals',
    title: 'Audit a workspace with ebe inspect',
    navTitle: 'ebe inspect',
    description:
      'Rules, semantic diffs, callers and data-flow slices, and recording, viewing and exporting traces.',
    parent: 'daemon-and-architecture',
    llms: 'guide',
  },
  {
    slug: 'distribution',
    sourcePath: 'docs/distribution.md',
    section: 'Tools and internals',
    title: 'Distribution: nightlies, releases and installs',
    navTitle: 'Distribution',
    description:
      'Installing and updating Ebe, the files of an install, how vendored packages are found, and the release process: nightlies, `cargo xtask`, the LLVM toolchain and licenses.',
    llms: 'guide',
  },
  {
    slug: 'editor-setup',
    sourcePath: 'docs/editor-setup.md',
    section: 'Tools and internals',
    title: 'Editor setup',
    navTitle: 'Editor setup',
    description:
      'The Zed and VS Code extensions, `ebe lsp` in other editors, and formatting with `ebe fmt`.',
    llms: 'guide',
  },
  {
    slug: 'agents',
    sourcePath: 'docs/agents.md',
    section: 'Tools and internals',
    title: 'Use Ebe with your coding agent',
    navTitle: 'Coding agents',
    description:
      'Installing the Ebe Agent Skill, offline docs with `ebe doc show`, the `AGENTS.md` that `ebe new` writes, and llms.txt.',
    llms: 'guide',
  },
  {
    slug: 'benchmarks',
    sourcePath: 'docs/benchmarks.md',
    section: 'Tools and internals',
    title: 'Benchmarks',
    navTitle: 'Benchmarks',
    description:
      'How long `ebe build` and `ebe check` take next to `cargo` on the same projects written in Rust, where the time goes, and how fast the compiled programs run next to Rust.',
    llms: 'optional',
  },
  {
    slug: 'benchmarks/history',
    sourcePath: 'docs/benchmarks/history.md',
    section: 'Tools and internals',
    title: 'Benchmark history',
    navTitle: 'History',
    description: 'Earlier build time measurements, each dated, newest first.',
    parent: 'benchmarks',
    llms: 'optional',
  },
  {
    slug: 'changelog',
    sourcePath: 'CHANGELOG.md',
    section: 'Project',
    title: 'Changelog',
    navTitle: 'Changelog',
    description:
      'The changes to the language, the core library, the tools and the vendored packages, by month, newest first.',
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
    title: 'The core library',
    description: 'The source of Vec, String, Map, Option, Result, formatting, math and I/O, written in Ebe.',
    repoPath: 'core',
  },
  {
    title: 'The inventory example',
    description: 'A program of several packages that uses structs, enums, `?`, `Drop` and `defer`.',
    repoPath: 'examples/inventory',
  },
  {
    title: 'The raylib package',
    description: 'A package that compiles raylib 6.2 from its C and Objective-C sources through `[native]`.',
    repoPath: 'vendor/raylib/ebe.toml',
  },
  {
    title: 'Brand and mascot kit',
    description: 'The ibex mascot, SVG icons, pipeline diagrams and color tokens.',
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

/** The pages that have other pages listed under them, such as the language reference. */
export function getParentSlugs(): string[] {
  return [...new Set(USER_DOCS.flatMap((doc) => (doc.parent ? [doc.parent] : [])))];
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
