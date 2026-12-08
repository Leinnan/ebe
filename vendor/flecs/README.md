# Flecs for Ebe

Bind [Flecs 4.2.0](https://github.com/SanderMertens/flecs/releases/tag/v4.2.0)
as an Ebe vendor package. Its archetype tables store entities with the same component
set together. The package builds its bundled C source and needs no installed Flecs library.

```toml
[dependencies]
flecs = { vendor = true }
```

```ebe
use flecs::{Cache, World};

#[copy]
struct Position { x: f32 }
struct Moving {}

fn main() {
    let mut world = World::new().unwrap();
    let position = unchecked { world.component::<Position>().unwrap() };
    let moving = world.tag::<Moving>().unwrap();
    let entity = world.spawn().unwrap();
    world.set(entity, position, Position { x: 1.0 }).unwrap();
    world.add_tag(entity, moving).unwrap();

    let movers = world.query([position.write(), moving.with()].as_slice(), Cache::Cached).unwrap();
    world.for_each_batch(movers, |batch| {
        let positions = unchecked { batch.write::<Position>(0) };
        for i in 0..positions.len() {
            positions[i].x += 2.0;
        }
    }).unwrap();
    assert_eq(world.get(entity, position).unwrap().x, 3.0);
}
```

- A `World` owns its registered objects and stays on its creating thread. Entity handles
  carry their generation and world identity. A stale entity cannot refer to its replacement.
  Point reads copy values out. Component types must be copyable, reference-free, pointer-free,
  nonempty, valid when zero-initialized, and aligned no more strictly than C allocations.
- Queries accept read, write, required, and excluded terms. Cache a query that runs repeatedly
  over the same world. Release a short-lived query with `remove_query`, or let the world
  release it. Column indices follow the term order. Batch views must stay in the callback
  and a mutable column view must be the column's only live view.
- Register a named update function with `add_system` and advance the pipeline with
  `progress`. A parallel function receives disjoint batches and may update its declared
  write columns. Make structural changes between updates on the owning thread, and
  synchronize any shared callback state. In Emscripten, the same pipeline runs on one thread.
- `set_parent` uses Flecs's `ChildOf` relationship, which deletes descendants when their parent
  is deleted. A marker can also name a custom relationship with several targets. Custom
  pairs are removed when a target is deleted.
- Observers receive entity IDs on add, set, or remove. Use `remove_observer` to stop receiving
  events. `World::set` emits Set events. Writes through a query or system column do not.
  World teardown removes observers before deleting the remaining entities.

Run the [headless movement example](examples/movement/main.ebe) from this directory
with `ebe run --example movement`. It also builds for `wasm32-emscripten`, `ios-sim`,
`ios`, and `android`. See the [ECS comparison](../../benchmarks/ecs/compare/README.md)
for workloads and measurements against Ebe's `world` package.
