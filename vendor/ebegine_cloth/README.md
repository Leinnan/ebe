# Cloth on the ebegine engine

Capes, banners, skirts and flags for [ebegine](../ebegine): Verlet points and sticks made
from a mesh, pinned to the cloth's place, to targets or to a skinned pose, with soft weights,
pushed out of tapered capsules, stepped at a fixed rate and drawn as a mesh that changes every
frame. A port of [bevy_silk](https://github.com/ManevilleF/bevy_silk) that runs on the CPU, on desktop and in a browser.

```toml
[dependencies]
ebegine = { path = "../../vendor/ebegine" }
ebegine_cloth = { path = "../../vendor/ebegine_cloth" }
```

```rust
use ebegine_cloth::{Cloth, ClothConfig, ClothFrame, ClothMesh, Pin, Sticks, sheet};

// a banner of 24 by 16 points hanging from its first row
let shape = sheet(24, 16, Vec3::new(0.08, 0.0, 0.0), Vec3::new(0.0, -0.08, 0.0));
let mut pins: Vec<Pin> = Vec::new();
for x in 0..24 {
    pins.push(Pin::new(x));
}
let mut banner = Cloth::of(&shape, pins.as_slice(), Sticks::Quads, at);
banner.settle_steps = 60;
let mut mesh = ClothMesh::new(gpu, "banner", &shape, true);
let config = ClothConfig::new();
// each frame
banner.update(frame.dt, &config, &ClothFrame::at(at).with_wind(wind), None);
mesh.update(gpu, &banner, at);
list.draw(mesh.mesh(), &material, at);
```

* `Cloth::new(positions, indices, pins, sticks, length, mode, transform, world)` welds the
  vertices at one place (texture seams) into one point and makes a stick of each edge:
  `Sticks::Quads` leaves out the last edge of each triangle (the diagonal of a quad, see
  `sheet`), `Sticks::Triangles` keeps it. `StickLength` is how long a stick wants to be,
  `StickMode::Fixed` keeps exactly that, `StickMode::Spring(min, max)` only pulls back
  outside that range of it. `Cloth::of(&builder, ...)` takes a `MeshBuilder`.
* A `Pin` holds a vertex at an `Anchor`: the cloth's own transform, `Anchor::to_target(i)`
  (target `i` of the frame: a hand, a pole), or `Anchor::skinned()`, where the skin puts it,
  with an offset. A weight of 1 holds the point fast; less pulls it that far each step.
  `pins_from_colors(colors, channel, anchor)` reads weights painted in the vertex colours.
* `cloth.update(dt, &config, &frame, colliders)` steps at `ClothConfig::time_step` (at most
  `max_steps` a frame), moving pins from last frame's places to the frame's across the steps.
  A pin that jumps further than `teleport` moves the whole cloth (`snap`) with no speed.
  `settle_steps` are taken at rest on the next update. `step` is one step by hand.
* `ClothColliders` are `ClothCapsule`s (`new`, `tapered`, `along(pose, model, from, to, ..)`
  between two bones) with a margin and a friction.
* `Cloth::skinned(&builder, ClothSkin::of(&builder)?, matrices, pins, ..)` is a cloth on a
  skinned mesh: it starts in the pose, its skinned pins follow it and a snap goes to it. The
  frame's matrices are the pose's skinning matrices in the world:
  `ClothFrame::at(model).skinned(world_matrices(model, pose.matrices(&skeleton).as_slice()))`.
* `ClothShape` puts a mesh's vertices where the points are (in the space of the transform
  it is drawn at) and works out smooth normals and, when the builder uses them, tangents;
  with a lining it has the other side too, facing the other way. `ClothMesh` sends it as a
  `DynamicMesh` each frame.

The tests are in [tests/ebegine_extras](../../tests/ebegine_extras/src/cloth), and
[`examples/cloth`](examples/cloth) is a flag in the wind and a cape on a
swaying body.

Not here (yet): self-collision, collision with anything but capsules, tearing, solving on
the GPU, and level of detail by distance (a game steps far cloths less often or not at all).
