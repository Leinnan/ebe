/**
 * Where each package of the API reference is listed: its group and category in the catalog,
 * the sidebar and /api.md. Every package `ebe doc --libraries` describes needs an entry; the
 * build fails on one that has none, so a new package is placed on purpose.
 *
 * Packages that are a C library's bindings (every file generated, such as `sdl3/sys`) are
 * listed apart, under "C bindings", whatever their category.
 */

export const CORE_CATEGORIES = [
  'Language & collections',
  'Text & data',
  'Files & OS',
  'Networking',
  'Concurrency',
  'Tooling & testing',
] as const;

export const VENDOR_CATEGORIES = ['Graphics & windows', 'GUI', 'Audio & media', 'Games', 'Networking', 'Security'] as const;

export type CoreCategory = (typeof CORE_CATEGORIES)[number];
export type VendorCategory = (typeof VENDOR_CATEGORIES)[number];
export type ApiCategory = CoreCategory | VendorCategory;

export const PACKAGE_CATEGORIES: Record<string, ApiCategory> = {
  // core
  core: 'Language & collections',
  'core/math': 'Language & collections',
  'core/rand': 'Language & collections',
  'core/reflect': 'Language & collections',
  'core/encoding': 'Text & data',
  'core/json': 'Text & data',
  'core/digest': 'Text & data',
  'core/io': 'Files & OS',
  'core/fs': 'Files & OS',
  'core/path': 'Files & OS',
  'core/glob': 'Files & OS',
  'core/env': 'Files & OS',
  'core/app': 'Files & OS',
  'core/os': 'Files & OS',
  'core/process': 'Files & OS',
  'core/dylib': 'Files & OS',
  'core/shell': 'Files & OS',
  'core/signal': 'Files & OS',
  'core/term': 'Files & OS',
  'core/time': 'Files & OS',
  'core/net': 'Networking',
  'core/url': 'Networking',
  'core/http': 'Networking',
  'core/http/ws': 'Networking',
  'core/thread': 'Concurrency',
  'core/sync': 'Concurrency',
  'core/cli': 'Tooling & testing',
  'core/testing': 'Tooling & testing',
  'core/hot': 'Tooling & testing',

  // vendor/
  raylib: 'Graphics & windows',
  sdl3: 'Graphics & windows',
  'sdl3/sys': 'Graphics & windows',
  sdl3_image: 'Audio & media',
  'sdl3_image/sys': 'Audio & media',
  sdl3_mixer: 'Audio & media',
  'sdl3_mixer/sys': 'Audio & media',
  sdl3_ttf: 'Audio & media',
  'sdl3_ttf/sys': 'Audio & media',
  imgui: 'GUI',
  'imgui/sys': 'GUI',
  imgui_glfw: 'GUI',
  imgui_raylib: 'GUI',
  imgui_sdl3: 'GUI',
  libui: 'GUI',
  gamekit: 'Games',
  box3d: 'Games',
  'box3d/sys': 'Games',
  box3d_raylib: 'Games',
  iroh: 'Networking',
  'iroh/protocol': 'Networking',
  'iroh/sys': 'Networking',
  'iroh/ticket': 'Networking',
  tls: 'Security',
};

/** Vendor packages shown on the home page, in order, when the data has them. */
export const FEATURED_PACKAGES = ['raylib', 'sdl3', 'imgui', 'libui', 'gamekit', 'tls'];

/** The group a library's packages are listed in. */
export function groupOf(library: string): 'Core' | 'Vendor' {
  return library === 'core' ? 'Core' : 'Vendor';
}

/** A package's category; throws for one that has none, which fails the build. */
export function categoryOf(id: string): ApiCategory {
  const category = PACKAGE_CATEGORIES[id];
  if (!category) {
    throw new Error(
      `The API package "${id}" has no category: add it to PACKAGE_CATEGORIES in site/src/api.manifest.ts.`,
    );
  }
  return category;
}
