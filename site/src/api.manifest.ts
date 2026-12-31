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

export const VENDOR_CATEGORIES = [
  'Text & data',
  'Graphics & windows',
  'GUI',
  'Audio & media',
  'Games',
  'Networking',
  'Security',
  'Profiling',
] as const;

export type CoreCategory = (typeof CORE_CATEGORIES)[number];
export type VendorCategory = (typeof VENDOR_CATEGORIES)[number];
export type ApiCategory = CoreCategory | VendorCategory;

export const PACKAGE_CATEGORIES: Record<string, ApiCategory> = {
  // core
  core: 'Language & collections',
  'core/bytes': 'Language & collections',
  'core/math3d': 'Language & collections',
  'core/simd': 'Language & collections',
  'core/math': 'Language & collections',
  'core/panic': 'Language & collections',
  'core/rand': 'Language & collections',
  'core/reflect': 'Language & collections',
  'core/encoding': 'Text & data',
  'core/json': 'Text & data',
  'core/schema': 'Text & data',
  'core/csv': 'Text & data',
  'core/msgpack': 'Text & data',
  'core/ron': 'Text & data',
  'core/toml': 'Text & data',
  'core/compress': 'Text & data',
  'core/zip': 'Text & data',
  'core/digest': 'Text & data',
  i18n: 'Text & data',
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
  'core/schema/http': 'Networking',
  'core/thread': 'Concurrency',
  'core/sync': 'Concurrency',
  'core/cli': 'Tooling & testing',
  'core/testing': 'Tooling & testing',
  'core/hot': 'Tooling & testing',

  // vendor/
  basisu: 'Graphics & windows',
  'basisu/sys': 'Graphics & windows',
  meshopt: 'Graphics & windows',
  raylib: 'Graphics & windows',
  sdl3: 'Graphics & windows',
  'sdl3/sys': 'Graphics & windows',
  wgpu: 'Graphics & windows',
  'wgpu/sys': 'Graphics & windows',
  wgpu_sdl3: 'Graphics & windows',
  texenc: 'Graphics & windows',
  gfx_core: 'Graphics & windows',
  gltf: 'Graphics & windows',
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
  phosphor: 'GUI',
  libui: 'GUI',
  raven: 'GUI',
  'raven/sys': 'GUI',
  input_sim: 'GUI',
  shellcore: 'GUI',
  'shellcore/app': 'GUI',
  'shellcore/bindgen': 'GUI',
  'shellcore/bridge': 'GUI',
  'shellcore/delta': 'GUI',
  'shellcore/http': 'GUI',
  'shellcore/kv': 'GUI',
  'shellcore/log': 'GUI',
  'shellcore/middleware': 'GUI',
  'shellcore/random': 'GUI',
  'shellcore/render': 'GUI',
  'shellcore/runtime': 'GUI',
  'shellcore/schema': 'GUI',
  'shellcore/sse': 'GUI',
  'shellcore/testing': 'GUI',
  'shellcore/time': 'GUI',
  ebegine: 'Games',
  'ebegine/app': 'Games',
  'ebegine/app/web': 'Games',
  'ebegine/assets': 'Games',
  'ebegine/audio': 'Games',
  'ebegine/files': 'Games',
  'ebegine/game': 'Games',
  'ebegine/golden': 'Games',
  'ebegine/draw2d': 'Games',
  'ebegine/gizmos': 'Games',
  'ebegine/gpu': 'Games',
  'ebegine/input': 'Games',
  'ebegine/anim': 'Games',
  'ebegine/kit': 'Games',
  'ebegine/layout': 'Games',
  'ebegine/post': 'Games',
  'ebegine/render': 'Games',
  'ebegine/shader': 'Games',
  'ebegine/sprite': 'Games',
  'ebegine/particles2d': 'Games',
  'ebegine/text': 'Games',
  'ebegine/tilemap': 'Games',
  'ebegine/ui': 'Games',
  collide2d: 'Games',
  ebegine_bake: 'Games',
  ebegine_box3d: 'Games',
  ebegine_cloth: 'Games',
  ebegine_dev: 'Games',
  lua: 'Games',
  nav: 'Games',
  ufbx: 'Games',
  yarn: 'Games',
  ebegine_imgui: 'Games',
  ebegine_world: 'Games',
  world: 'Games',
  world_imgui: 'Games',
  flecs: 'Games',
  box3d: 'Games',
  'box3d/sys': 'Games',
  box3d_ragdoll: 'Games',
  box3d_raylib: 'Games',
  netcode: 'Networking',
  netcode_box3d: 'Networking',
  netcode_iroh: 'Networking',
  netcode_world: 'Networking',
  mcp: 'Networking',
  iroh: 'Networking',
  'iroh/protocol': 'Networking',
  'iroh/sys': 'Networking',
  'iroh/ticket': 'Networking',
  zstd: 'Text & data',
  tls: 'Security',
  tracy: 'Profiling',
  'tracy/sys': 'Profiling',
};

/** Vendor packages shown on the home page, in order, when the data has them. */
export const FEATURED_PACKAGES = [
  'ebegine',
  'wgpu',
  'sdl3',
  'box3d',
  'world',
  'iroh',
  'mcp',
  'imgui',
  'raylib',
  'libui',
  'tls',
  'tracy',
];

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
