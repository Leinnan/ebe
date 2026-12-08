# meshoptimizer for Ebe

[meshoptimizer](https://github.com/zeux/meshoptimizer) 1.3 (MIT), built from source with the
package on every target, the browser included: meshes made simpler for levels of detail, and
their triangles and vertices put in the order the GPU reads fastest.

```toml
[dependencies]
meshopt = { path = "../../vendor/meshopt" }
```

```rust
use meshopt;

// positions: three floats a vertex; indices: three a triangle
let cached = meshopt::optimize_vertex_cache(indices.as_slice(), positions.len() / 3);
// half the triangles, keeping the shape within 1% of the mesh's size
let half = meshopt::simplify(cached.as_slice(), positions.as_slice(), 3, cached.len() / 2, 0.01, 0);
println("{} indices, error {}", half.indices.len(), half.error * meshopt::simplify_scale(positions.as_slice(), 3));
```

What the package wraps:

| Function | What it does |
|---|---|
| `simplify`, `simplify_with_attributes` | Collapse edges down to a target index count or error, keeping borders and attribute seams (`SIMPLIFY_*` options: lock border, absolute error, prune, regularize, permissive) |
| `simplify_sloppy` | Reach the target at any cost, joining what was apart: for the farthest level |
| `simplify_scale` | The mesh's size, which turns a relative error into one in its units |
| `optimize_vertex_cache`, `optimize_overdraw`, `optimize_vertex_fetch` | Reorder triangles for the post-transform cache and for less overdraw; reorder vertices for fetch |
| `generate_vertex_remap`, `remap_indices`, `remap_vertices` | Join copies of the same vertex |

Positions are passed as `[f32]` with a stride in floats, the position the first three;
vertices for fetch and remapping are bytes with a size in bytes. Indices are 32 bits.

`ebegine` uses it for `MeshLods` (`ebegine::render::lods`): a chain of simpler meshes made
from a `MeshBuilder`, each with the error it was simplified to, chosen per instance by how
many pixels that error covers on screen.

## The sources

`native/meshoptimizer/src` is every `.cpp` of `src` and `meshoptimizer.h` from the `v1.3`
tag, unchanged, with `LICENSE.md` beside it. The bindings in `src/ffi.ebe` cover only the
functions above; the rest of the C API (meshlets, encoding, quantization) is built but not
bound. To update: replace the sources from a newer tag, add any new `.cpp` to `ebe.toml`,
check the signatures in `ffi.ebe` against the header, and bump `VERSION`.
