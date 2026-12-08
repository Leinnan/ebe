# ufbx

FBX files (and OBJ) read with [ufbx](https://github.com/ufbx/ufbx) 0.23.1, which resolves
what FBX keeps apart (Maya's pre- and post-rotations, pivots, rotation orders, scale
inheritance, geometric transforms) into plain node transforms.

- `Scene::load(bytes, &options)`: `LoadOptions::new()` reads everything converted to Y up,
  right-handed and metres (in the nodes, geometry and animation, with no extra root);
  `LoadOptions::rig()` leaves out the vertices; `.as_written()` keeps the file's own axes
  and units. `Scene::settings` says what the file was written in (axes, metres a unit,
  frame rate).
- `Scene::nodes`: ufbx's root first, then every node with its name, parent, children, local
  transform at rest, mesh and whether it is a bone. `order()` puts parents first,
  `world(node)` gives a node's place at rest, `find(name)`.
- `Scene::stacks` (each clip's name, start and end in seconds), `evaluate(stack, node,
  time)` and `pose(stack, time)` for where nodes are at a time.
- `Scene::to_document(rate)`: the whole scene as a `gltf::Document`, nodes numbered as in
  the scene: meshes triangulated with a primitive per material (UVs flipped to glTF's),
  a skin for each skinned mesh with its four strongest weights a vertex, materials from
  ufbx's PBR values, an image for each texture (embedded bytes, or none when the file is
  beside the FBX: `Scene::textures()` names it), and each stack baked into keys from its
  start (`rate` a second where curves are not linear, with key reduction).
  `Document::to_glb` writes it as a `.glb`; `examples/convert` does that from the
  command line.

```ebe
let scene = Scene::load(fs::read("character.fbx")?.as_slice(), &LoadOptions::new())?;
let walk = scene.stack_named("Walk").unwrap();
let pose = scene.pose(walk, 0.5);
fs::write("character.glb", scene.to_document(30.0)?.to_glb("me").as_slice())?;
```

`testdata/bend.fbx` (33 KB) is made by `testdata/make_bend.py` with Blender: a tube skinned
to two bones and a one-second bend.

## Native code

`native/ufbx` is ufbx 0.23.1 (MIT or the Unlicense, by Samuli Raivio), the `ufbx.c` and
`ufbx.h` the ufbx 0.11.5 crate carries, unchanged. `native/shim/shim.c` is a small C API
over it that hands out numbers, strings and finished triangle lists, so the Ebe side never
lays out ufbx's structs. Verified on macOS and Linux; Windows is not.

```toml
[dependencies]
ufbx = { path = "../../vendor/ufbx" }
```
