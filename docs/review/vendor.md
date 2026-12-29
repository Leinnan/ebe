# Vendored packages

Part of the technical review of Ebe at commit 57414ae; see [README.md](README.md) for the method, the verdict scale and the index of all findings. Directory names such as `vendor/probe` are the reviewer's temporary probe projects; they are not kept, and every finding carries the sources it needs.

Scope: every package under `vendor/` on `main` at 57414ae (55 tracked packages; a first pass
ran on 30e6f6f, and everything below was re-run on 57414ae with the rebuilt compiler), surveyed, not reviewed
in depth. What was done for each: manifest and README read, examples and tests counted, the
package checked (`ebe check`), every example built (`ebe build --examples`), the unit tests run
where they need no window, and headless examples run and compared with what their header
comments and READMEs promise. Compiler: `target/debug/ebe` (Cranelift, dev profile), macOS
arm64. Nothing was built for LLVM, Linux, Windows, the browser, iOS or Android.

How it was run without writing into the repository: `git archive 57414ae vendor | tar -x` into
the work directory (`vendor/main/vendor/`), `EBE_VENDOR` set to that copy, and each package built
in place in the copy, with a private `EBE_CACHE_DIR` (`vendor/cache`). An out-of-repo project (`vendor/probe`) with `world`, `meshopt`, `zstd`
and `nav` as `{ vendor = true }` built and ran against the copy, with the snippets from
those packages' READMEs pasted in. Without `EBE_VENDOR`, `ebe doctor` from `target/debug`
reports "55 packages in <checkout>/vendor, from the checkout this `ebe` was built from"
(`crates/ebe-engine/src/vendor.rs`: `EBE_VENDOR`, then the baked `EBE_REPO_VENDOR`, then
`<install>/vendor` beside `toolchain.json`), as `docs/packages-and-native.md` says.

Headline: **all 55 packages pass `ebe check`, all 50 example programs in 33 packages build, and
every unit test that was run passes (360 tests in 30 packages, plus the doc examples: run for
the headless packages, compiled with `ebe test --doc --no-run` for the window ones).** No package is an empty shell: a
grep for `todo(`, "not implemented", "unimplemented" and "stub" over all Ebe sources finds
nothing but one comment copied from wgpu's header. Every bundled third-party library and
asset has its licence beside it. The findings are four small ones, all still present on main.
Since 30e6f6f `vendor/` gained `raven` (258 of the 408 changed files) and small edits to
`ebegine`, `ebegine_bake`, `flecs`, `libui`, `netcode`, `netcode_world`, `world` and
`world_imgui`; none changed a result.

## Inventory and verdicts

Columns: Ebe lines are `src/` and tests without examples; native = C/C++/ObjC/Rust source
and header files shipped; Ex = examples; T = `#[test]` functions in `*_test.ebe`; D = fenced
blocks in doc comments, counted by their fences (those marked `no_run` are compiled only). "Checked" says what was
actually done: `ran` (tests and/or example executed), `built only`.

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| basisu (Basis Universal transcoder, C++) | Unverified | built only | - | 351 lines, 10 native; README; Ex 0, T 0, D 1 (ran, ok). Only user is ebegine. |
| box3d (Box3D physics, C) | Usable, with gaps | ran | - | 11,520 lines, 108 native; README; Ex 0, T 0, D 2 (ran, ok). Exercised by the `sleds` example (ran) and four window examples (built). |
| box3d_canvas (debug draw of Box3D on canvas) | Usable, with gaps | ran | - | 174 lines; README; Ex 0, T 2 (pass). |
| box3d_ragdoll (ragdolls from skeletons) | Unverified | built only | - | 2,807 lines; README; Ex 1 (window, built), T 0, D 0. |
| box3d_raylib (Box3D drawn with raylib) | Unverified | built only | - | 289 lines; README; Ex 2 (window, built), T 0, D 0. |
| canvas (2D drawing on OpenGL, stb_truetype) | Usable, with gaps | ran | - | 1,616 lines, 2 native; README; Ex 0, T 8 (pass). Drawing itself not exercised without a GL context. |
| collide2d (2D collision space, pure Ebe) | Solid | ran | - | 2,076 lines; README; Ex 1 (ran, output as described), T 12 (pass), D 1. |
| ebegine (game engine on wgpu + SDL3) | Usable, with gaps | ran | - | 68,946 lines, 3 native; README (507 lines); Ex 12 (all built); T 0 in the package, D 87 fenced blocks (81 compile as examples, most `no_run`). `showcase --headless` ran and matched its golden picture. |
| ebegine_bake (asset baking for ebegine) | Usable, with gaps | ran | - | 437 lines; README; Ex 1 (built), T 4 (pass). |
| ebegine_box3d (Box3D in ebegine) | Unverified | built only | - | 220 lines; README; Ex 0, T 0, D 1 (compiled). |
| ebegine_cloth (cloth simulation) | Unverified | built only | - | 991 lines; README; Ex 1 (window, built), T 0, D 0. |
| ebegine_dev (dev overlay) | Usable, with gaps | ran | - | 669 lines; README (17 lines); Ex 1 (built), T 2 (pass, headless GPU). |
| ebegine_imgui (Dear ImGui on ebegine) | Unverified | built only | - | 782 lines; README; Ex 1 (window, built), T 0, D 2 (compiled). |
| ebegine_world (world ECS glue for ebegine) | Usable, with gaps | ran | - | 859 lines; README (13 lines); Ex 0, T 4 (pass, headless GPU). |
| engine3d (3D runtime on raylib) | Usable, with gaps | ran | - | 4,630 lines; README; Ex 1 (window, built), T 8 (pass), D 9 (6 no_run). |
| engine3d_sdl (the same on SDL3 + GL) | Usable, with gaps | ran | - | 6,419 lines; README; Ex 0, T 17 (pass), D 9 (6 no_run). No example of its own; used by `gamekit_sdl/examples/physics`. |
| flecs (flecs ECS, C) | Solid | ran | - | 971 lines, 3 native; README; Ex 1 (ran), T 5 (pass). |
| gamekit (game helpers on raylib) | Usable, with gaps | ran | - | 5,424 lines; README; Ex 2 (window, built), T 12 (+3 elsewhere; 15 pass). |
| gamekit_sdl (the same on SDL3) | Usable, with gaps | ran | - | 2,920 lines; README; Ex 1 (window, built), T 22 (pass). |
| gfx_core (images, colours shared by renderers) | Usable, with gaps | ran | - | 639 lines; README (19 lines); Ex 0, T 3 (pass). |
| gl (OpenGL bindings) | Unverified | built only | - | 2,037 lines, 1 native (Windows loader); README; Ex 0, T 0, D 0. Linked through canvas, engine3d_sdl, gamekit_sdl. |
| gltf (glTF 2.0 reader and writer, pure Ebe) | Solid | ran | - | 2,956 lines; README lists what is not read; Ex 0, T 11 (pass), D 2. Written by `ufbx convert` (ran). |
| i18n (CSV translations, plurals) | Solid | ran | - | 629 lines; README; Ex 1 (ran: Polish plural forms and the German fallback as the header says), T 7 (pass), D 3. |
| imgui (Dear ImGui via dcimgui) | Unverified | built only | - | 10,086 lines, 23 native; README (244 lines); Ex 0, T 0, D 8 (compiled). |
| imgui_glfw (ImGui on GLFW + GL) | Unverified | built only | - | 242 lines, 60 native; README; Ex 1 (window, built). |
| imgui_raylib (ImGui on raylib) | Unverified | built only | - | 81 lines, 5 native; README; Ex 1 (window, built). |
| imgui_sdl3 (ImGui on SDL3 renderer) | Unverified | built only | - | 207 lines, 4 native; README; Ex 1 (window, built; also links sdl3_image, _mixer, _ttf). |
| imgui_sdl3_gl (ImGui on SDL3 + GL) | Unverified | built only | - | 76 lines, 1 native; README; Ex 0, D 1 (compiled). |
| iroh (QUIC by public key, Rust via cargo) | Usable, with gaps | ran | - | 1,931 lines, 8 native + cargo crate; README; Ex 1 (built, not run: network), D 2 (no_run). Built offline in 62 s; the loopback test of netcode_iroh passes over it. |
| libui (native GUI toolkit, C/ObjC) | Unverified | built only | - | 3,770 lines, 202 native; README; Ex 1 (window, built), D 1 (no_run). |
| lua (Lua 5.4, sandboxed) | Solid | ran | - | 2,302 lines, 55 native; README; Ex 1 (ran: quest saved and resumed), T 16 (pass), D 3. |
| mcp (Model Context Protocol server/client, pure Ebe) | Solid | ran | - | 2,966 lines; README (21 lines); Ex 1 + bridge (ran: `initialize`, `tools/call` over loopback HTTP answered, bad arguments rejected with a clear message), T 6 (pass), D 3. |
| meshopt (meshoptimizer, C++) | Solid | ran | - | 360 lines, 22 native; README says which part of the C API is bound; Ex 0, T 7 (pass), D 1; README snippet ran in `probe`. |
| nav (grid and navmesh pathfinding, pure Ebe) | Usable, with gaps | ran | - | 831 lines; README (11 lines); Ex 1 (ran), T 3 (pass). Three tests for grid A*, navmesh funnel and crowd avoidance is thin. |
| netcode (client/server netcode, pure Ebe) | Solid | ran | - | 4,134 lines; README; Ex 0 of its own, T 28 (pass), D 7 (4 no_run). Exercised by `arena` and `sleds` (ran). |
| netcode_box3d (rollback for Box3D bodies) | Usable, with gaps | ran | VEND-002, VEND-003 | 1,062 lines; no README; Ex 1 (ran: predicts, rolls back, converges; leak report at exit), T 5 (pass). |
| netcode_iroh (netcode transport over iroh) | Usable, with gaps | ran | VEND-002 | 317 lines; no README; Ex 0, T 1 (pass, two endpoints on this machine, relays off). |
| netcode_world (replication of a `world`) | Solid | ran | - | 2,717 lines; README; Ex 1 (ran in-process and solo: joins, rollbacks, lag-compensated hits), T 15 (pass), D 5. |
| phosphor (icon font for ImGui) | Usable, with gaps | ran | - | 1,636 lines (mostly generated constants); README; Ex 0, T 3 (pass). |
| raven (Raven 0.3.1 GUI library, C/ObjC) | Usable, with gaps | ran | VEND-004 | 8,041 lines (most of it generated `sys` declarations), 314 native; README (169 lines, shows `{ vendor = true }`); Ex 2 (window, built), T 0, D 1 (no_run). A headless probe (`raven_probe`: `init_headless`, widgets, a fired action, XML parse, `draw`) ran with the right answers. Its only test is an `#[ignore]`d Rust test in `crates/ebe-engine/tests/raven.rs`. |
| raylib (raylib 6.2, C) | Unverified | built only | - | 8,021 lines, 120 native; README; Ex 3 (window, built), T 0, D 9 (5 compiled, 4 no_run). |
| sdl3 (SDL 3, C) | Usable, with gaps | ran | - | 11,977 lines, 1,295 native (249 compiled on macOS); README (235 lines); Ex 0, T 2 (pass), D 2. |
| sdl3_image | Unverified | built only | - | 474 lines, 46 native; README; Ex 0, T 0, D 0. Linked by `imgui_sdl3/examples/sketch` and gfx_core. |
| sdl3_mixer | Unverified | built only | - | 637 lines, 46 native; README; Ex 0, T 0, D 0. |
| sdl3_ttf (with FreeType) | Unverified | built only | - | 893 lines, 486 native; README; Ex 0, T 0, D 0. |
| texenc (BC7/BC5/ASTC encoders, KTX2) | Solid | ran | - | 1,358 lines, 47 native; README; Ex 1 (ran: PNG to KTX2 with `--check`, 48.4 dB), T 11 (pass). |
| tls (TLS over OpenSSL for core::http) | Unverified | built only | VEND-002 | 518 lines, 1 native shim; no README; Ex 1 (`fetch`, built, not run: network), T 0, D 3 (all no_run). Needs the system's OpenSSL. |
| tracy (Tracy profiler client) | Unverified | built only | - | 641 lines, 86 native; README; Ex 1 (built), D 3. |
| ufbx (FBX/OBJ reader, C) | Solid | ran | - | 852 lines, 3 native; README; Ex 1 (ran: `--info` and FBX to .glb on the bundled test file), T 6 (pass). |
| wgpu (wgpu-native via cargo; Dawn in the browser) | Unverified | built only | - | 8,931 lines, 10 native + cargo crate; README (230 lines); Ex 0, D 2 (compiled). Built offline in 34 s; ran indirectly through ebegine's headless tests. |
| wgpu_sdl3 (wgpu surface on an SDL window) | Unverified | built only | - | 497 lines, 1 native; README; Ex 1 (window, built). |
| world (ECS after Bevy's, pure Ebe) | Solid | ran | - | 10,741 lines; README (436 lines); Ex 0, T 116 pass (+9 doc); README's opening snippet ran in `probe`. |
| world_imgui (inspector for a world) | Usable, with gaps | ran | - | 318 lines; README; Ex 1 (window, built), T 2 (pass). |
| yarn (Yarn Spinner runtime, pure Ebe) | Solid | ran | - | 2,477 lines; README; Ex 1 (ran `--auto`: options, plurals, markup, functions), T 13 (pass), D 3. Needs dialogues compiled ahead by an outside Rust tool, as the README says. |
| zstd (Zstandard 1.5.7, C) | Solid | ran | - | 520 lines, 63 native; README; Ex 1 (ran: frames interchange with the system `zstd` both ways), T 6 (pass), D 2. |
| READMEs' dependency snippet | Usable, with gaps | ran | VEND-001 | 44 of 52 READMEs show `path = "../../vendor/<name>"`; two (`flecs`, `raven`) show `{ vendor = true }`. |
| Root `README.md` claims about vendor packages | Solid | ran | - | Every `vendor/...` link in the root README exists; the described examples exist and build. |

Verdict counts: Solid 14 (13 packages + root README claims), Usable with gaps 22 (21 packages
+ README snippets), Unverified 21 (all build; window or network examples not run), Partial 0,
Facade 0, Broken 0.

## Assessments

### Build health (all packages)
`ebe check` is clean for all 55 (warnings only: seven in `ebegine`, two in
`iroh`, one in `gl`). `ebe build --examples` built all 50 example programs: the C libraries compile
from source in seconds to half a minute each on this machine (SDL3: 249 files, 12–25 s;
texenc 25 s; raven, 167 files, 6 s; libui 4 s), and the two cargo-built packages built offline from the local crate
registry (`wgpu` 34 s, `iroh` 62 s) – on a machine without the crates downloaded this needs
the network, which was not tested.

### Pure-Ebe libraries (world, netcode*, mcp, yarn, i18n, gltf, collide2d, nav)
These are the strongest part of `vendor/`: real unit suites (`world` 116 tests, `netcode` 28,
`netcode_world` 15, `yarn` 13, `collide2d` 12, `gltf` 11) and headless examples whose output
matches their descriptions. `arena` (netcode_world) and `sleds` (netcode_box3d) simulate a
lossy network in one process and report rollbacks and convergence as documented. `mcp`'s
`counter` answered real JSON-RPC over loopback HTTP. `nav` is the thinnest: 831 lines, three
tests, an 11-line README.

### Small C/C++ libraries (zstd, lua, meshopt, texenc, ufbx, flecs, basisu, tracy, tls)
`zstd`, `lua`, `meshopt`, `texenc`, `ufbx` and `flecs` have tests and working command-line
examples; zstd frames interchange with the system's `zstd` in both directions. The READMEs
are frank about what is bound and what is left out (meshopt, zstd, gltf). `basisu` has one
doc example and no test or example of its own. `tls` and `tracy` were only built; `tls` has
no in-package test (its three doc examples are `no_run`) and no README.

### Window and GPU packages (raylib, sdl3*, imgui*, libui, gamekit*, engine3d*, box3d renderers, wgpu*, ebegine*)
All build and link their examples; none was run with a window. Where a package has
headless unit tests they pass (`gamekit` 15, `gamekit_sdl` 22, `engine3d` 8, `engine3d_sdl`
17, `canvas` 8, `ebegine_bake`/`_dev`/`_world` 10 together on a headless GPU device).
`ebegine`'s `showcase --headless --still --no-panel --size 480x270 --tier high --frames 8
--golden examples/showcase/golden` rendered with "0 errors" and reported "the picture is the
one kept as hall_high_taa", so the engine's renderer does run on Metal through wgpu here.
The binding packages (`raylib`, `imgui*`, `libui`, `sdl3_image/_mixer/_ttf`, `gl`, `wgpu`)
have no `*_test.ebe` at all; their tests are Rust integration tests in
`crates/ebe-engine/tests/` (`raylib.rs`, `imgui.rs`, `libui.rs`, `sdl3.rs`, `wgpu.rs`,
`ebegine.rs`, ...), which were read but not run. `ebegine` at 68,946 lines has no in-package
unit test either: `ebe test` in it runs only doc examples.

### Licences and attribution
Every bundled third-party source tree has its licence file beside it (`native/<lib>/LICENSE*`
for basisu, box3d, flecs, imgui/dcimgui, glfw, rlImGui, iroh-c-ffi, libui, lua,
meshoptimizer, raylib, SDL and its three satellites, FreeType, bc7f, astcenc, tracy, ufbx,
wgpu-native, emdawnwebgpu, zstd); `stb_truetype.h` carries its own in the header; fonts and
the one model used by examples have `LICENSE*` files in their `assets/` directories. Nothing
missing was found.

## Findings

### VEND-001: Package READMEs show a repository-relative `path` dependency, not `{ vendor = true }`
- Status: fixed. Checked at 6415328d on 2026-12-22. No README has a repository path, and the snippets of 50 READMEs resolve with `ebe tree` in new projects.
- Severity: low
- Kind: docs mismatch
- Feature: READMEs' dependency snippet
- Checked: ran

**Evidence**
44 of the 52 package READMEs open with a manifest snippet of the form (this one is
`vendor/zstd/README.md:8-11`):

```toml
[dependencies]
zstd = { path = "../../vendor/zstd" }
```

Only `vendor/flecs/README.md` and `vendor/raven/README.md` show `{ vendor = true }`. The root README (line 133-141) and
`docs/packages-and-native.md` ("Vendor packages") say `vendor = true` is how these packages
are used, and an installed toolchain has no checkout to point a path into. A project outside
the repository that copies the snippet:

`readme_dep/ebe.toml`
```toml
[package]
name = "readme_dep"
version = "0.1.0"

[dependencies]
zstd = { path = "../../vendor/zstd" }
```

`readme_dep/src/main.ebe`
```rust
use zstd;

fn main() {
    let packed = zstd::compress("hello".bytes(), zstd::DEFAULT_LEVEL).unwrap();
    println("{}", packed.len());
}
```

`ebe run` (Cranelift, `target/debug` at 57414ae, fresh daemon):
```
error: dependency `zstd`: directory `../../vendor/zstd` does not exist
 --> ebe.toml:1:1
  |
1 | [package]
  | ^

error: `zstd/default`: `zstd` is not a dependency
 --> ebe.toml:1:1
  |
1 | [package]
  | ^
```

With `zstd = { vendor = true }` the same program builds and runs (see `vendor/probe`). Two
side notes on the diagnostic: both errors point at line 1 (`[package]`) rather than at the
dependency's line, and the second error is noise that follows from the first.

List of READMEs with the path form: `grep -l 'path = "\.\./' vendor/*/README.md`.

**Expected**
A package's README tells a user of an installed compiler how to depend on it.

**Suggested direction**
Replace the snippets with `<name> = { vendor = true }` (or `ebe add <name> --vendor`); keep the
`path` form only where a README talks about working inside the checkout.

**Acceptance criteria**
- `grep -l 'path = "\.\./\.\./vendor' vendor/*/README.md` prints nothing.
- Each README's dependency snippet, pasted into a fresh `ebe new` project outside the
  repository, resolves.
- (Optional) the "directory does not exist" error points at the dependency's line, and no
  second `<name>/default` error follows it.

**Size**: S
**Related**: VEND-002

### VEND-002: `tls`, `netcode_box3d` and `netcode_iroh` have no README
- Status: fixed. Checked at 6415328d on 2026-12-22. All 56 packages have a README, and the one of `tls` names the OpenSSL packages.
- Severity: low
- Kind: docs mismatch
- Feature: tls, netcode_box3d, netcode_iroh
- Checked: ran

**Evidence**
```
$ ls vendor/tls/README.md vendor/netcode_box3d/README.md vendor/netcode_iroh/README.md
ls: vendor/tls/README.md: No such file or directory
ls: vendor/netcode_box3d/README.md: No such file or directory
ls: vendor/netcode_iroh/README.md: No such file or directory
```
The other 52 packages have one. The root `README.md` (lines 36 and 38) links `vendor/tls/`
as the place to read about HTTPS and WSS; the directory holds only `ebe.toml`, `src/`,
`native/shim.c` and `examples/fetch`. `tls` is also the one package that needs a system
library (OpenSSL through pkg-config), which is explained in `docs/packages-and-native.md` and
in comments of `vendor/tls/ebe.toml`, not where a user of the package looks first.
`netcode_box3d` and `netcode_iroh` are described only inside `vendor/netcode/README.md`.

**Expected**
Each shipped package says what it is, what it needs and how to use it.

**Suggested direction**
A short README for each: for `tls`, the OpenSSL requirement per platform, `tls::install`-style
set-up for `core::http`, and the `fetch` example; for the two netcode packages, a pointer to
the netcode README plus their own API list and the `sleds` example.

**Acceptance criteria**
- `ls vendor/*/README.md | wc -l` equals the number of packages.
- `vendor/tls/README.md` names the OpenSSL requirement and how to install it on macOS, Linux
  and Windows.

**Size**: S
**Related**: VEND-001

### VEND-003: The `sleds` example of `netcode_box3d` ends with a leak report
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `the_sleds_example_ends_with_nothing_left_allocated` passes.
- Severity: low
- Kind: bug
- Feature: netcode_box3d
- Checked: ran

**Evidence**
In a copy of `vendor/netcode_box3d` (with `EBE_VENDOR` naming the copy of `vendor/`):

```
ebe build --example sleds          # Cranelift, dev
.ebe/build/examples/sleds 4
```

Standard output is as the example's header promises (statistics for two bots, then
`859 datagrams sent, 44 lost on the way`; the numbers vary from run to run), exit status 0.
Standard error, every run:

```
ebe: when the program ended, 3 blocks (600 bytes) were still allocated and nothing referred to them
  2 blocks, 400 bytes, the first allocation #18, allocated at:
    new
    field
    new
    local
    main
  1 block, 200 bytes, the first allocation #9, allocated at:
    new
    field
    new
    local
    main
  (EBE_LEAKS=0 leaves this report out)
```

Cause: `vendor/netcode_box3d/examples/sleds/main.ebe:81-92` (`field()`) makes a Box3D world
with `World::new(&def)`; the server and each of the two clients keep one
(`GameServer::new`, line 139; `GameClient::new`, line 281). `box3d::World` is a handle that
has to be given back with `World::destroy` (`vendor/box3d/src/world.ebe:201-203` on main), and the
example never calls it: the only `destroy()` calls in the file are for bodies (lines 169 and
365). Three worlds, three blocks of 200 bytes.

None of the other headless examples that were run (`squash`, `phrasebook`, `quest`,
`village`, `route`, `volley`, `movement`, `arena`, `convert`, `bake`, `counter`) prints a leak
report.

**Expected**
A shipped example exits without a leak report, and shows a reader that a Box3D world has to
be destroyed.

**Suggested direction**
Destroy the three worlds when `local`, `serve` and `join` finish (a `close(self)` on
`GameServer` and `GameClient`).

**Acceptance criteria**
- `sleds 4` prints nothing on standard error.
- A test (or the repository's example runner) fails when a vendor example that runs headless
  ends with a leak report.

**Size**: S
**Related**: none

### VEND-004: Several shipped packages have no test and no runnable example of their own
- Status: partly fixed. Checked at 6415328d on 2026-12-22. Each listed package has a doc example or a test. `tls` has no loopback test of its own, `basisu` tests read stored files, and `ebe test` was not run in the packages.
- Severity: low
- Kind: test gap
- Feature: basisu, gl, sdl3_image, sdl3_mixer, sdl3_ttf, imgui_sdl3_gl, box3d_ragdoll, box3d_raylib, ebegine_cloth, ebegine_box3d, tls, raven
- Checked: ran

**Evidence**
Counting `#[test]` functions in `src/*_test.ebe`, fenced examples in doc comments and
directories under `examples/`:

| Package | Ebe lines | Tests | Doc examples | Examples |
|---|---|---|---|---|
| gl | 2,037 | 0 | 0 | 0 |
| sdl3_image | 474 | 0 | 0 | 0 |
| sdl3_mixer | 637 | 0 | 0 | 0 |
| sdl3_ttf | 893 | 0 | 0 | 0 |
| basisu | 351 | 0 | 1 | 0 |
| imgui_sdl3_gl | 76 | 0 | 1 | 0 |
| ebegine_box3d | 220 | 0 | 1 | 0 |
| box3d_ragdoll | 2,807 | 0 | 0 | 1 (window) |
| box3d_raylib | 289 | 0 | 0 | 2 (window) |
| ebegine_cloth | 991 | 0 | 0 | 1 (window) |
| tls | 518 | 0 | 3 (all `no_run`) | 1 (needs a server) |
| raven | 8,041 | 0 | 1 (`no_run`) | 2 (window) |

`ebe test` in `gl`, `sdl3_image`, `sdl3_mixer` or `sdl3_ttf` reports
`test result: ok. 0 passed; 0 failed`. For these packages the only thing a user of an
installed toolchain can verify is that they compile. Some are covered from outside the
package by Rust integration tests that need the repository (`crates/ebe-engine/tests/sdl3.rs`
mentions the three SDL satellites, `box3d_ragdoll.rs` the ragdolls, `ebegine.rs` the cloth,
`raven.rs` Raven, in tests marked `#[ignore]`);
no test in `crates/*/tests/*.rs` names `basisu` or `imgui_sdl3_gl` (`grep -l` finds
nothing; they are reached only through packages that depend on them). The pure parts are testable without a window: `box3d_ragdoll`
(2,807 lines of skeleton and joint set-up), `ebegine_cloth`'s solver, `basisu` transcoding
of a small KTX2 made by `texenc`, `raven` through `raven::init_headless` (as
`raven_probe/src/main.ebe` in the work directory does), `sdl3_image`/`sdl3_ttf` decoding into surfaces, `tls`
against a server on this machine with a certificate made for the test.

**Expected**
Each shipped package has at least one check that runs with `ebe test` in the package.

**Suggested direction**
Add a small `*_test.ebe` to each where a window is not needed (list above); for `gl` and
`imgui_sdl3_gl` a doc example compiled by `ebe test` is enough.

**Acceptance criteria**
- `ebe test` in each package of the table runs at least one test or compiled doc example.
- `basisu` has a round trip test with `texenc`; `tls` has a loopback handshake test that
  runs offline.

**Size**: M
**Related**: none

## Not covered

- Nothing was run with a window: all examples of `raylib`, `sdl3`-based packages, `imgui*`,
  `libui`, `gamekit*`, `engine3d*`, `box3d_raylib`, `box3d_ragdoll`, `wgpu_sdl3`, `ebegine*`
  (except `showcase --headless`), `world_imgui` were only built. Whether they draw correctly
  is Unverified.
- Network examples not run: `iroh/examples/echo`, `tls/examples/fetch`, the `serve`/`join`
  modes of `sleds` and `arena`. `tracy/examples/demo` was built, not run against a Tracy
  server.
- Only macOS arm64 with the Cranelift dev build. Not checked: LLVM and release builds,
  Linux, Windows, `wasm32-emscripten`, iOS, Android, and every `[native.<other platform>]`
  section of the manifests.
- The cargo-built packages (`wgpu`, `iroh`) were built with `CARGO_NET_OFFLINE=true` from
  crates already in the local registry; a first build on a clean machine was not tested.
- The Rust integration tests in `crates/ebe-engine/tests/` that cover vendor packages
  (`just test-vendor`) were read for coverage only, not run.
- No in-depth API review of any package: binding completeness against the C headers, the
  correctness of `ebegine`'s renderer, netcode under real networks and the ECS's semantics
  were not examined beyond their own tests and examples.
- `raven`: only the headless path was run (`raven_probe`); its two window examples and its
  Vulkan, Win32, UIKit, Android and WebGL back ends were not.
- Doc examples of window packages were compiled (`ebe test --doc --no-run`), not run.
- Environment note (first pass, on 30e6f6f): partway through, the shared `EBE_CACHE_DIR` named in the brief had its
  extracted `core/*.ebe` files replaced by the text `junk` (by another process, not this
  review), which made every compile fail with "cannot find type `String`". The whole sweep
  on 57414ae used a private cache directory, `vendor/cache`, and did not touch the shared one.
- All four findings were re-run on 57414ae with a fresh daemon and reproduce unchanged; the
  outputs pasted above are from 57414ae. Nothing was fixed between the two commits.
