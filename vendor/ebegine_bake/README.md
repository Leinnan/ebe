# ebegine_bake

Turnkey build-time asset baker for [ebegine](../ebegine): connects
[`BakeManifest`](../ebegine/src/assets/baker.ebe) to [`texenc`](../texenc) for BC7/BC5/ASTC
KTX2 encoding, mipmap generation, sprite atlas packing, WGSL directive checking, and `.pak`
archive creation (MonoGame MGCB parity).

## Supported rule `kind` values

- `copy` (default): copies matched bytes unchanged
- `premultiply`: premultiplies alpha of PNGs
- `shader_check` validates WGSL `#ifdef`/`#endif` directives.
- `fbx_to_glb` imports FBX or OBJ with ufbx and writes a GLB with animations sampled at
  30 Hz. Use self-contained input when textures must travel with the model.
- `glb_optimize` reorders eligible GLB triangle indices with meshoptimizer to improve
  vertex-cache reuse and reduce overdraw. It preserves the file's metadata and other
  binary data. It skips blended, morphed, or compressed primitives, and leaves shared
  or sparse index data alone.
- `ktx2_color`: BC7 sRGB + linear mip chain + Zstd supercompression
- `ktx2_data`: BC7 linear + mip chain
- `ktx2_normal`: BC5 tangent-space normal map + renormalized mip chain
- `ktx2_astc_color` / `ktx2_astc_data`: ASTC 4×4 for mobile GPUs

Set `output_ext = "ktx2"` on KTX2 rules so `.png` inputs emit `.ktx2` outputs, and set
`quality = "fastest" | "fast" | "default" | "slow" | "slowest"`.


## Target-specific rules

Rules are evaluated in declaration order. A rule with a `targets` list is eligible
only when the bake is run for a name in that list. Put specific rules ahead of a
fallback that applies to all targets. Each pak contains the entries selected for
its run. Use a distinct `out_dir` for each target when retaining loose files from
multiple builds.

```toml
out_dir = "baked"
pak = "content.pak"

[[rules]]
glob = "raw/*.png"
strip_prefix = "raw"
targets = ["desktop"]
kind = "ktx2_color"
output_ext = "ktx2"

[[rules]]
glob = "raw/*.png"
strip_prefix = "raw"
targets = ["mobile"]
kind = "ktx2_astc_color"
output_ext = "ktx2"

[[rules]]
glob = "raw/*.png"
strip_prefix = "raw"
kind = "copy"
```

Pass the target explicitly to `bake_for_target` or `bake_project_for_target`.
From the baker package, the CLI example accepts the same optional target name.

```sh
ebe run --example bake -- path/to/game path/to/game/assets.toml mobile
```
