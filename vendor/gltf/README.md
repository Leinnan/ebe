# gltf

glTF 2.0 files in plain Ebe, read from their bytes so a model can come from a pak as well as
a folder: `Document::from_glb(bytes)` for binary files (`.glb`), and
`Document::from_gltf(text, |uri| ...)` for a `.gltf` whose buffer and images are files beside
it, each opened by the closure from the URI the file names it with (`%20` and the like
decoded).

- `nodes`: the node tree (name, parent, children, local transform, mesh, skin); `world(node)`
  works out a node's place in the scene.
- `meshes`: each primitive's positions, normals, tangents, both UV sets, colours, joints,
  weights and indices, decoded to floats and 32-bit indices whatever the file stores, and its
  material; its morph targets (`Primitive::targets`: how far each position and normal
  moves) and the mesh's default `weights`.
- `materials`: glTF's metallic-roughness materials whole: factors and textures, normal scale,
  occlusion strength, emissive and `KHR_materials_emissive_strength`, alpha mode and cut-off,
  double-sidedness, `KHR_materials_unlit`, and `KHR_texture_transform`; and the layers
  of the newer extensions, factors and textures: `KHR_materials_clearcoat`, `_sheen`,
  `_anisotropy`, `_specular`, `_ior`, `_transmission`, `_volume` and
  `_diffuse_transmission` (`Material::layered` says whether there are any).
- `images` (still encoded; decode with `gfx_core::Image::decode`), `textures` and `samplers`.
- `skins` (joints, inverse bind matrices) and `animations` (keyed translations, rotations,
  scales and morph weights, `Path::Weights` with `Channel::weights`).

Not read: Draco and meshopt compression, sparse accessors, the tangents of morph targets,
more than one buffer, and buffers or images inside the file (`data:` URIs).

## Writing

`Writer` builds a `.glb` part by part from the same types (`Mesh`, `Material`, `Node`,
`Skin`, `Animation`, `Image`), each numbered as it is added: positions get their bounds,
indices are 32-bit, joints 16-bit; images go in the buffer or stay files (`image_uri`, KTX2
too); materials get the `KHR_materials_*` extensions their layers need, and an emissive
colour brighter than 1 is split into a colour and `KHR_materials_emissive_strength`.
Anything else is JSON text: `extras(part, index, json)` on any part, `extension(material,
name, json)`, `use_extension`. `Document::to_glb(generator)` writes a document read whole
(without what it does not keep: extras, cameras, lights), and `glb_parts(bytes)` /
`glb_of(json, bin)` take a file apart and put it back together to edit its JSON.

```ebe
let mut w = Writer::new("example");
let wall = w.texture_of_uri("wall", "image/ktx2", "textures/wall.ktx2");
let mut stone = Material::new("stone");
stone.base_color_texture = Some(TextureRef::of(wall));
let material = w.material(&stone);
let mut p = Primitive::new();
p.positions = positions;
p.indices = indices;
p.material = Some(material);
let mut mesh = Mesh::new("house");
mesh.primitives.push(p);
let mut node = Node::new("house");
node.mesh = Some(w.mesh(&mesh));
let root = w.node(&node);
w.extras(Part::Node, root, "{\"kind\":\"house\"}");
w.scene("house", [root].as_slice());
fs::write("house.glb", w.to_glb().as_slice())?;
```

```toml
[dependencies]
gltf = { path = "../../vendor/gltf" }
```

[`engine3d_sdl`](../engine3d_sdl)'s `Model` puts a `Document` on the GPU.
