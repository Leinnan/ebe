# world_imgui for Ebe

A Dear ImGui inspector over a [`vendor/world`](../world/README.md) `World`: the entities on
the left as a tree of parents and children named by their `Name`s (or a flat list that a
filter narrows down), and on the right the components of the one picked, each shown with
`imgui::inspect` as an editor. Changing a value marks the component changed, so the systems
watching for changes see it. Components of types the world has not registered are listed by
name. Registered resources open under their own header, and the inspector displays
parent and child links as read-only values. A `storage` header shows `World::stats()`: the
component tables with their sizes and bytes, groups, observers and pending changes.

```toml
[dependencies]
world = { path = "../../vendor/world" }
world_imgui = { path = "../../vendor/world_imgui" }
```

```rust
use world_imgui::Inspector;

world.register::<Health>();             // #[reflect] types only
world.register_resource::<Settings>();
let mut inspector = Inspector::new();

// each frame, between the ImGui backend's new frame and its render:
inspector.draw("World", &mut world);
```

`contents(world)` draws the same into a window the program opened itself, and
`select(Some(e))` picks an entity and opens the tree down to it.

The package has no backend: draw it with `ebegine_imgui`, `imgui_sdl3` or another.
[`examples/inspector`](examples/inspector/main.ebe) is an orrery run
by a world's `Runner` with the inspector beside it, on ebegine.
