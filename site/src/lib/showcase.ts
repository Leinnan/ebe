/**
 * The programs on the showcase page: renders, browser demos and examples, all taken from the
 * vendor packages' `examples/` directories and the top-level `examples/`.
 */
import sponzaImg from '../assets/showcase/sponza_high_taa.png';
import galleryImg from '../assets/showcase/gallery_high_taa.png';
import hallImg from '../assets/showcase/hall_high_taa.png';
import type { ImageMetadata } from 'astro';

export type ShowcaseCategory =
  | 'Games and 3D'
  | 'Networking'
  | 'GUI and tools'
  | 'Agents and scripting'
  | 'Systems';

export const SHOWCASE_CATEGORIES: ShowcaseCategory[] = [
  'Games and 3D',
  'Networking',
  'GUI and tools',
  'Agents and scripting',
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
    title: 'Sled race',
    subtitle: 'vendor/engine3d/examples/sled: engine3d, Box3D and raylib',
    description:
      'A sled race down a mountain slope, with cascaded shadows, instanced trees and Box3D physics. It is built for the browser with --target wasm32-emscripten.',
    controls: 'Click the canvas first. A and D or the arrow keys steer, W or Up pushes, S or Space brakes, R respawns.',
    // prose-allow: units
    sizeLabel: '2.8 MB of WebAssembly',
    examplePath: 'vendor/engine3d/examples/sled',
    demoPath: '/demos/sled/',
    tags: ['3D Game', 'Box3D Physics', 'wasm32-emscripten'],
  },
  {
    id: 'physics',
    title: 'Box3D physics sandbox',
    subtitle: 'vendor/box3d_raylib/examples/physics: Box3D and raylib',
    description:
      'A stack of rigid bodies to knock over. Box3D’s C sources are compiled through [native] together with the Ebe code, and the result draws with WebGL.',
    controls: 'Click to throw a sphere. Space orbits the camera, Tab shows debug drawing, R resets.',
    // prose-allow: units
    sizeLabel: '2.4 MB of WebAssembly',
    examplePath: 'vendor/box3d_raylib/examples/physics',
    demoPath: '/demos/physics/',
    tags: ['Physics', 'C Interop', 'wasm32-emscripten'],
  },
  {
    id: 'hud',
    title: 'Game HUD',
    subtitle: 'vendor/gamekit/examples/hud: 2D layout and widgets',
    description:
      'In-game menus and HUD widgets from gamekit. The same code builds for the desktop and the browser.',
    controls: 'Click the canvas first. Tab opens the menu.',
    // prose-allow: units
    sizeLabel: '1.0 MB of WebAssembly',
    examplePath: 'vendor/gamekit/examples/hud',
    demoPath: '/demos/hud/',
    tags: ['2D UI', 'Widgets', 'wasm32-emscripten'],
  },
];

export const VISUAL_SHOWCASE: VisualShowcaseItem[] = [
  {
    id: 'sponza',
    title: 'Sponza with PBR and TAA',
    subtitle: 'ebegine showcase, high quality tier',
    description:
      'Clustered lighting, cascaded shadow maps, physically based materials, screen-space reflections and temporal anti-aliasing (TAA). ebegine is written in Ebe and draws with WebGPU in an SDL3 window.',
    image: sponzaImg,
    alt: 'The Sponza atrium rendered by ebegine with physically based materials, reflections and TAA',
    examplePath: 'vendor/ebegine/examples/showcase',
    command: 'cd vendor/ebegine && ebe run --example showcase --release -- --scene assets/fetched/Sponza/Sponza.gltf --taa',
    tags: ['WebGPU', 'PBR', 'TAA', 'Clustered lighting'],
    packages: ['ebegine', 'wgpu', 'sdl3'],
  },
  {
    id: 'gallery',
    title: 'glTF material gallery',
    subtitle: 'ebegine showcase with --gallery',
    description:
      'The glTF material extensions: clear coat, sheen, anisotropy and transmission, with soft shadows and area lights. The same code runs on desktop GPUs and on WebGPU in the browser.',
    image: galleryImg,
    alt: 'Spheres with clear coat, sheen, glass and metal materials rendered by ebegine',
    examplePath: 'vendor/ebegine/examples/showcase',
    command: 'cd vendor/ebegine && ebe run --example showcase --release -- --gallery assets/fetched --taa',
    tags: ['glTF 2.0', 'Transmission', 'WGSL', 'Soft shadows'],
    packages: ['ebegine', 'gltf', 'wgpu'],
  },
  {
    id: 'hall',
    title: 'Lighting and culling test hall',
    subtitle: 'ebegine showcase with a Dear ImGui panel',
    description:
      'A test scene with switches for GPU-driven culling, occlusion culling, light probes for indirect light, bloom, depth of field and motion blur. The panel shows the GPU time of each render pass.',
    image: hallImg,
    alt: 'A hall rendered by ebegine with volumetric light, shadows and reflections',
    examplePath: 'vendor/ebegine/examples/showcase',
    command: 'cd vendor/ebegine && ebe run --example showcase --release',
    tags: ['Render graph', 'GPU culling', 'Dear ImGui', 'Bloom'],
    packages: ['ebegine', 'ebegine_imgui', 'imgui'],
  },
];

export const EXAMPLE_SHOWCASE: ExampleShowcaseItem[] = [
  {
    id: 'ebegine-sled',
    name: 'ebegine-sled',
    category: 'Games and 3D',
    summary:
      'The sled race on ebegine, with Box3D physics. It runs on the desktop and in the browser.',
    command: 'cd vendor/ebegine && ebe run --example sled --release',
    examplePath: 'vendor/ebegine/examples/sled',
    packages: ['ebegine', 'box3d', 'ebegine_box3d'],
    targets: ['macOS', 'Linux', 'Windows', 'WebGPU'],
  },
  {
    id: 'ebegine-cloth',
    name: 'ebegine-cloth',
    category: 'Games and 3D',
    summary:
      'Cloth simulated each frame, blown by wind and pushed by colliders, drawn by ebegine.',
    command: 'cd vendor/ebegine_cloth && ebe run --example cloth --release',
    examplePath: 'vendor/ebegine_cloth/examples/cloth',
    packages: ['ebegine', 'ebegine_cloth'],
    targets: ['Desktop', 'WebGPU'],
  },
  {
    id: 'netcode-world',
    name: 'netcode-world',
    category: 'Networking',
    summary:
      'A server-authoritative entity component system (ECS) world replicated to clients over UDP, with client-side prediction, interpolation and typed messages.',
    command: 'cd vendor/netcode_world && ebe run --example arena',
    examplePath: 'vendor/netcode_world/examples/arena',
    packages: ['world', 'netcode_world'],
    targets: ['Desktop'],
  },
  {
    id: 'iroh-echo',
    name: 'iroh-echo',
    category: 'Networking',
    summary:
      'A peer-to-peer echo over QUIC that connects by a ticket holding a public key, through NATs. vendor/iroh builds the iroh Rust crate with [native.cargo].',
    command: 'cd vendor/iroh && ebe run --example echo -- accept',
    examplePath: 'vendor/iroh/examples/echo',
    packages: ['iroh', 'iroh/protocol', 'iroh/ticket'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'mcp-counter',
    name: 'mcp-counter',
    category: 'Agents and scripting',
    summary:
      'A Model Context Protocol (MCP) server that coding agents call over HTTP or standard input and output. The tool schemas come from #[reflect] structs.',
    command: 'cd vendor/mcp && ebe run --example counter',
    examplePath: 'vendor/mcp/examples/counter',
    packages: ['mcp', 'core/reflect'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'world-inspector',
    name: 'world-inspector',
    category: 'GUI and tools',
    summary:
      'An inspector for the entities, components and resources of a vendor/world ECS, drawn with Dear ImGui.',
    command: 'cd vendor/world_imgui && ebe run --example inspector',
    examplePath: 'vendor/world_imgui/examples/inspector',
    packages: ['world', 'world_imgui', 'imgui'],
    targets: ['Desktop'],
  },
  {
    id: 'ledger',
    name: 'ledger',
    category: 'GUI and tools',
    summary:
      'A desktop app with native controls from vendor/libui: AppKit on macOS, GTK 3 on Linux and Win32 on Windows.',
    command: 'cd vendor/libui && ebe run --example ledger',
    examplePath: 'vendor/libui/examples/ledger',
    packages: ['libui'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'raven-hello',
    name: 'raven-hello',
    category: 'GUI and tools',
    summary:
      'A window with panels and controls from vendor/raven. It uses AppKit and Metal on macOS, X11 or Wayland and Vulkan on Linux, Win32 on Windows, UIKit on iOS, NativeActivity on Android and WebGL 2 in the browser.',
    command: 'cd vendor/raven && ebe run --example hello',
    examplePath: 'vendor/raven/examples/hello',
    packages: ['raven'],
    targets: ['macOS', 'Linux', 'Windows', 'iOS', 'Android', 'Browser'],
  },
  {
    id: 'sketch',
    name: 'sketch',
    category: 'GUI and tools',
    summary:
      'A drawing program that uses SDL3, SDL_image, SDL_ttf, SDL_mixer and Dear ImGui, all compiled from their C sources.',
    command: 'cd vendor/imgui_sdl3 && ebe run --example sketch',
    examplePath: 'vendor/imgui_sdl3/examples/sketch',
    packages: ['sdl3', 'sdl3_image', 'sdl3_ttf', 'sdl3_mixer', 'imgui_sdl3'],
    targets: ['Desktop', 'Browser'],
  },
  {
    id: 'lua-quest',
    name: 'lua-quest',
    category: 'Agents and scripting',
    summary:
      'Lua 5.4 embedded in an Ebe program, with typed callbacks and handles. A Lua error is returned as a value and does not crash the host.',
    command: 'cd vendor/lua && ebe run --example quest',
    examplePath: 'vendor/lua/examples/quest',
    packages: ['lua'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
  {
    id: 'yarn-village',
    name: 'yarn-village',
    category: 'Agents and scripting',
    summary:
      'Runs branching dialogue written in Yarn Spinner, with options, commands, functions and markup.',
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
      'Sends frames, zones and plots to the Tracy profiler while the program runs. Tracy’s C++ client is compiled through [native].',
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
      'A program of several packages that shows directory packages, Result with the ? operator, Drop, defer and the core collections.',
    command: 'cd examples/inventory && ebe run',
    examplePath: 'examples/inventory',
    packages: ['core', 'core/io'],
    targets: ['macOS', 'Linux', 'Windows'],
  },
];
