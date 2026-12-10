/**
 * Curated showcase of real-world programs, WebGPU renders, and multi-domain examples
 * built in Ebe (the vendor packages' `examples/` and the top-level `examples/`).
 */
import sponzaImg from '../assets/showcase/sponza_high_taa.png';
import galleryImg from '../assets/showcase/gallery_high_taa.png';
import hallImg from '../assets/showcase/hall_high_taa.png';
import type { ImageMetadata } from 'astro';

export type ShowcaseCategory =
  | 'Games & 3D'
  | 'Networking & P2P'
  | 'GUI & Tools'
  | 'AI & Scripting'
  | 'Systems';

export const SHOWCASE_CATEGORIES: ShowcaseCategory[] = [
  'Games & 3D',
  'Networking & P2P',
  'GUI & Tools',
  'AI & Scripting',
  'Systems',
];

export interface VisualShowcaseItem {
  id: string;
  title: string;
  subtitle: string;
  description: string;
  image: ImageMetadata;
  alt: string;
  examplePath: string;
  command: string;
  tags: string[];
  packages: string[];
}

export interface ExampleShowcaseItem {
  id: string;
  name: string;
  category: ShowcaseCategory;
  summary: string;
  command: string;
  examplePath: string;
  packages: string[];
  targets?: string[];
}

export interface WasmDemoItem {
  id: string;
  title: string;
  subtitle: string;
  description: string;
  controls: string;
  sizeLabel: string;
  examplePath: string;
  demoPath: string;
  tags: string[];
}

export const WASM_DEMOS: WasmDemoItem[] = [
  {
    id: 'sled',
    title: 'Alpine Sled Race',
    subtitle: 'vendor/engine3d/examples/sled · engine3d + Box3D + raylib',
    description:
      'Race sleds down an alpine mountain slope with 3D cascaded shadows, instanced trees, and Box3D rigid-body physics—compiled straight from Ebe to WebAssembly via --target wasm32-emscripten.',
    controls: 'Click canvas to focus · A/D or Arrows steer · W/Up push · S/Space brake · R respawn',
    sizeLabel: '2.8 MB WASM',
    examplePath: 'vendor/engine3d/examples/sled',
    demoPath: '/demos/sled/',
    tags: ['3D Game', 'Box3D Physics', 'wasm32-emscripten'],
  },
  {
    id: 'physics',
    title: 'Box3D Rigid-Body Sandbox',
    subtitle: 'vendor/box3d_raylib/examples/physics · Box3D + raylib',
    description:
      'Interactive 3D rigid-body physics stack compiled from Ebe and Box3D’s C source via [native], running live in your browser’s WebGL canvas.',
    controls: 'Click to throw sphere · Space to orbit · Tab for debug · R to reset',
    sizeLabel: '2.4 MB WASM',
    examplePath: 'vendor/box3d_raylib/examples/physics',
    demoPath: '/demos/physics/',
    tags: ['Physics', 'C Interop', 'wasm32-emscripten'],
  },
  {
    id: 'hud',
    title: 'Interactive Game HUD',
    subtitle: 'vendor/gamekit/examples/hud · 2D layout & widgets',
    description:
      'Responsive in-game UI and HUD widgets rendered in WebAssembly—proving Ebe compiles interactive desktop & web graphics from one codebase.',
    controls: 'Click canvas to focus · Press Tab for the interactive menu',
    sizeLabel: '1.0 MB WASM',
    examplePath: 'vendor/gamekit/examples/hud',
    demoPath: '/demos/hud/',
    tags: ['2D UI', 'Widgets', 'wasm32-emscripten'],
  },
];

export const VISUAL_SHOWCASE: VisualShowcaseItem[] = [
  {
    id: 'sponza',
    title: 'Sponza Palace — PBR & TAA',
    subtitle: 'ebegine-showcase · WebGPU High Tier',
    description:
      'Clustered lighting, cascaded directional shadows, metallic/roughness PBR materials, screen-space reflections, and temporal anti-aliasing — rendered by ebegine, written in Ebe on WebGPU and SDL 3.',
    image: sponzaImg,
    alt: 'Sponza Palace rendered in Ebe using ebegine WebGPU with PBR materials, reflections, and TAA',
    examplePath: 'vendor/ebegine/examples/showcase',
    command: 'cd vendor/ebegine && ebe run --example showcase --release -- --scene assets/fetched/Sponza/Sponza.gltf --taa',
    tags: ['WebGPU', 'PBR', 'TAA', 'Clustered Lights'],
    packages: ['ebegine', 'wgpu', 'sdl3'],
  },
  {
    id: 'gallery',
    title: 'glTF Material Gallery',
    subtitle: 'ebegine-showcase --gallery',
    description:
      'Physical material pipeline supporting clear coat, sheen, anisotropy, transmissive glass, soft shadows, and area lights — running the same code on desktop GPUs and browser WebGPU.',
    image: galleryImg,
    alt: 'glTF material gallery showing clear coat, sheen, transmissive glass, and metallic spheres rendered in Ebe',
    examplePath: 'vendor/ebegine/examples/showcase',
    command: 'cd vendor/ebegine && ebe run --example showcase --release -- --gallery assets/fetched --taa',
    tags: ['glTF 2.0', 'Glass & Sheen', 'WGSL', 'Soft Shadows'],
    packages: ['ebegine', 'gltf', 'wgpu'],
  },
  {
    id: 'hall',
    title: 'Real-Time Lighting & GPU Culling Hall',
    subtitle: 'ebegine-showcase · Frame Graph & ImGui',
    description:
      'Interactive test hall with live ImGui toggles for GPU indirect culling, occlusion culling, bounce light probes, bloom, depth of field, motion blur, and per-pass GPU timings.',
    image: hallImg,
    alt: '3D lighting test hall rendered in Ebe with volumetric lighting, shadows, and reflections',
    examplePath: 'vendor/ebegine/examples/showcase',
    command: 'cd vendor/ebegine && ebe run --example showcase --release',
    tags: ['Frame Graph', 'GPU Culling', 'Dear ImGui', 'Bloom'],
    packages: ['ebegine', 'ebegine_imgui', 'imgui'],
  },
];

export const EXAMPLE_SHOWCASE: ExampleShowcaseItem[] = [
  {
    id: 'ebegine-sled',
    name: 'ebegine-sled',
    category: 'Games & 3D',
    summary:
      '3D alpine sled race built on ebegine (WebGPU + SDL 3) and Box3D rigid-body physics, targeting both native desktops and browsers.',
    command: 'cd vendor/ebegine && ebe run --example sled --release',
    examplePath: 'vendor/ebegine/examples/sled',
    packages: ['ebegine', 'box3d', 'ebegine_box3d'],
    targets: ['macOS', 'Linux', 'Windows', 'WebGPU'],
  },
  {
    id: 'ebegine-cloth',
    name: 'ebegine-cloth',
    category: 'Games & 3D',
    summary:
      'Real-time simulated cloth interacting with wind and colliders on top of ebegine’s lit 3D renderer.',
    command: 'cd vendor/ebegine_cloth && ebe run --example cloth --release',
    examplePath: 'vendor/ebegine_cloth/examples/cloth',
    packages: ['ebegine', 'ebegine_cloth'],
    targets: ['Desktop', 'WebGPU'],
  },
  {
    id: 'netcode-world',
    name: 'netcode-world',
    category: 'Networking & P2P',
    summary:
      'Authoritative Bevy-style ECS world replicated over UDP/netcode with client prediction, interpolation, and typed messages.',
    command: 'cd vendor/netcode_world && ebe run --example arena',
    examplePath: 'vendor/netcode_world/examples/arena',
    packages: ['world', 'netcode_world'],
    targets: ['Desktop'],
  },
  {
    id: 'iroh-echo',
    name: 'iroh-echo',
    category: 'Networking & P2P',
    summary:
      'Peer-to-peer QUIC echo dialled by public key ticket across NATs via vendor/iroh (built directly from Rust source via [native.cargo]).',
    command: 'cd vendor/iroh && ebe run --example echo -- accept',
    examplePath: 'vendor/iroh/examples/echo',
    packages: ['iroh', 'iroh/protocol', 'iroh/ticket'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'mcp-counter',
    name: 'mcp-counter',
    category: 'AI & Scripting',
    summary:
      'Model Context Protocol server driven by coding agents over streamable HTTP or stdio, generating JSON Schemas automatically from #[reflect] structs.',
    command: 'cd vendor/mcp && ebe run --example counter',
    examplePath: 'vendor/mcp/examples/counter',
    packages: ['mcp', 'core/reflect'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'world-inspector',
    name: 'world-inspector',
    category: 'GUI & Tools',
    summary:
      'Live entity, component, and resource inspector pairing vendor/world (ECS with change detection) with Dear ImGui.',
    command: 'cd vendor/world_imgui && ebe run --example inspector',
    examplePath: 'vendor/world_imgui/examples/inspector',
    packages: ['world', 'world_imgui', 'imgui'],
    targets: ['Desktop'],
  },
  {
    id: 'ledger',
    name: 'ledger',
    category: 'GUI & Tools',
    summary:
      'Native desktop application built with vendor/libui — using real AppKit on macOS, GTK 3 on Linux, and Win32 on Windows via C callbacks.',
    command: 'cd vendor/libui && ebe run --example ledger',
    examplePath: 'vendor/libui/examples/ledger',
    packages: ['libui'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'raven-hello',
    name: 'raven-hello',
    category: 'GUI & Tools',
    summary:
      'Native window, panels and controls through vendor/raven — AppKit and Metal on macOS, X11/Wayland and Vulkan on Linux, Win32 on Windows, UIKit on iOS, NativeActivity on Android, and WebGL 2 in the browser.',
    command: 'cd vendor/raven && ebe run --example hello',
    examplePath: 'vendor/raven/examples/hello',
    packages: ['raven'],
    targets: ['macOS', 'Linux', 'Windows', 'iOS', 'Android', 'Browser'],
  },
  {
    id: 'sketch',
    name: 'sketch',
    category: 'GUI & Tools',
    summary:
      'Interactive drawing & media sandbox exercising SDL 3, SDL_image, SDL_ttf, SDL_mixer, and Dear ImGui all compiled from C source.',
    command: 'cd vendor/imgui_sdl3 && ebe run --example sketch',
    examplePath: 'vendor/imgui_sdl3/examples/sketch',
    packages: ['sdl3', 'sdl3_image', 'sdl3_ttf', 'sdl3_mixer', 'imgui_sdl3'],
    targets: ['Desktop', 'Browser'],
  },
  {
    id: 'lua-quest',
    name: 'lua-quest',
    category: 'AI & Scripting',
    summary:
      'Sandboxed Lua 5.4 runtime embedded directly in Ebe with typed callbacks, handles, and safe error isolation.',
    command: 'cd vendor/lua && ebe run --example quest',
    examplePath: 'vendor/lua/examples/quest',
    packages: ['lua'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'yarn-village',
    name: 'yarn-village',
    category: 'AI & Scripting',
    summary:
      'Branching game dialogue runner executing compiled Yarn Spinner stories with options, commands, functions, and markup.',
    command: 'cd vendor/yarn && ebe run --example village',
    examplePath: 'vendor/yarn/examples/village',
    packages: ['yarn'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'tracy-demo',
    name: 'tracy-demo',
    category: 'Systems',
    summary:
      'Live frame profiling, zones, and custom telemetry plots streaming to the Tracy profiler GUI over C++ [native] bindings.',
    command: 'cd vendor/tracy && ebe run --example demo',
    examplePath: 'vendor/tracy/examples/demo',
    packages: ['tracy'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'inventory',
    name: 'inventory',
    category: 'Systems',
    summary:
      'Idiomatic multi-package tour covering directory packages, Result with automatic ? error wrapping, Drop, defer, and core collections.',
    command: 'cd examples/inventory && ebe run',
    examplePath: 'examples/inventory',
    packages: ['core', 'core/io'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
];
