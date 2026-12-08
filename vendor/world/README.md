# world for Ebe

A small entity store for games, after Bevy's ECS, written in Ebe with no dependencies: a
`World` of entities with components of any types, queries over them, resources, messages,
relationships, observers and changes put off until it is safe to make them. It runs the
same on a dedicated server with no window as in a game, on one thread or, for the systems
that ask for it, on several.

```toml
[dependencies]
world = { path = "../../vendor/world" }
```

```rust
use world::{Cursor, Entity, Query, Read, World, Write};

struct Position { x: f32, y: f32 }
struct Velocity { x: f32, y: f32 }
struct Dead {}
struct Hit { target: Entity, damage: i32 }

let mut world = World::new();
let ball = world.spawn_with((Position { x: 0.0, y: 0.0 }, Velocity { x: 1.0, y: 2.0 }));

let moving = Query::<(Write<Position>, Read<Velocity>)>::new().without::<Dead>();
moving.for_each(&mut world, |_world, _entity, row| {
    let (position, velocity) = row;
    position.x += velocity.x;
    position.y += velocity.y;
});

world.send(Hit { target: ball, damage: 3 });
let mut cursor = Cursor::new();
for hit in world.read::<Hit>(&mut cursor) {
    world.defer_despawn(hit.target);
}
world.apply_deferred();
```

## Entities and components

- Use `spawn()` and `insert(e, value)` to create an entity with components, or
  `spawn_with((a, b, ..))` for a bundle of two to eight. `insert` returns the previous
  component, if any. `despawn(e)` removes the entity and its components. Generations prevent
  a stale entity from finding what reused its slot.
- `insert_bundle(e, (a, b))` gives several at once, and `spawn_batch(n, |i| (a, b))` spawns
  `n`. Every component of a bundle is in place before any hook runs.
- `with_component::<T, R>(e, visit)` gives `visit` an `&T`. `edit_component::<T, R>`
  gives it a `&mut Mut<T>` that records changes on mutable access. Both return `None`
  when the component is absent. `component::<T>(e)` clones the component into an owned value.
- Use `remove::<T>`, `has::<T>`, `count::<T>`, `single_entity::<T>`, and `component_names`
  to remove components or inspect their presence.
- `require::<A, B>(|| B { .. })` gives every entity that gets an `A` without a `B` the
  `B` that the closure makes, before `A`'s hooks run, as Bevy's required components do.
  Requirements chain.
- `clone_entity(e)` spawns a copy with every registered component (see *The registry*)
  whose type can be cloned, relationships aside.
- `spawned_tick(e)` and `is_spawned(e)` say when an entity was spawned.

## Queries

A `Query` describes the component data it visits as a term or a tuple of terms (up to
eight, nested tuples for more, sixteen in all):

| Term | Yields | Visits |
| --- | --- | --- |
| `Read<T>` | `&T` | entities with a `T` |
| `Write<T>` | `&mut Mut<T>`, which marks a change on mutable dereference | entities with a `T` |
| `Ref<T>` | `&Ref<T>`, which reads as `T` and has `is_changed()` and `is_added()` | entities with a `T` |
| `Opt<Read<T>>`, `Opt<Write<T>>` | `Option<..>` | entities with or without a `T` |
| `Has<T>` | `bool`, without borrowing the component | entities with or without a `T` |

Filters narrow it down: `with::<C>()`, `without::<C>()`, `changed::<C>()`, `added::<C>()`,
`any_of::<(A, B)>()` (at least one of them), `spawned()` (spawned since the system last
ran) and `matching(|entity| ..)`. The description can be reused across frames and worlds.

- `for_each` visits all matches, `find_map` stops at the first owned result, and `count`
  counts them.
- `get(world, e, visit)` visits one entity when it matches, `contains(world, e)` asks
  whether it does, `for_each_of(world, entities, visit)` visits a list in its order,
  `single(world, visit)` visits the only match, and `entities(world)` lists the matches.
- `for_each_sorted_by_key(world, key, visit)` visits them in the order of a key.
- `for_each_slice(world, |w, entities, columns| ..)` visits runs of rows as slices: `[T]`
  for read terms and a `MutSlice<T>` for writes, which marks every component changed when
  taken with `as_mut_slice()`, or one with `get_mut(i)`. It needs a query over one
  component, or over components that a group owns (see *Groups*); a filter splits the rows
  into runs.

Each visit drives from the smallest required table (or a group, below), including tables
named by `with::<C>()`. Tables filled in the same order keep an entity at the same row in
each, which saves the sparse lookup. Component references and edit handles are valid only
inside their callback. Copy or clone values you need afterwards.

The callback receives a `QueryWorld` for scoped access. You can read the same pool again
through shared access, edit a disjoint pool, lend helpers that take a `&World` the
world with `world()` (its reads are checked the same way), reserve entities with `spawn()`
(alive at the next `apply_deferred`), and enqueue `defer_insert`, `defer_remove`, `defer_despawn`,
`defer_change` and messages. Conflicting component access and immediate structural
changes panic, naming the system that ran into them. Apply deferred changes after the
callback returns. Schedules flush commands after each system.

### Migrating from the unscoped API

| Previous API | Replacement |
| --- | --- |
| `world.build().with(a).with(b).id()` | `spawn_with((a, b))` |
| `world.query::<A>()` and `query2` through `query6` | `Query::<Read<A>>::new()` or a tuple of terms, then `for_each`, `find_map`, or `count` |
| `get::<T>`, `get_mut::<T>`, `single::<T>` | `with_component`, `edit_component`, `Query::get` or `Query::single` |
| `reflect`, `reflect_mut` | `with_reflected`, `edit_reflected` |

## Groups

`world.group::<(Position, Velocity)>()` keeps the tables of its types in step, as EnTT's
owning groups do: the entities that have all of them come first in each table, in the same
order. A query whose required components include all of a group's visits those rows with no
lookups at all and can read them as slices:

```rust
world.group::<(Position, Velocity)>();
Query::<(Write<Position>, Read<Velocity>)>::new().for_each_slice(&mut world, |_world, _entities, columns| {
    let (mut positions, velocities) = columns;
    let positions = positions.as_mut_slice();
    for i in 0..positions.len() {
        positions[i].x += velocities[i].x;
    }
});
```

Giving and taking a grouped component costs a swap in each of the group's tables. A table
can be in one group only. `group_len::<(A, B)>()` says how many entities a group holds.

`sort::<T>(compare)` puts a table in order, so that the queries it drives visit in that
order (draw order, nearby things together); in a group the group's rows are sorted and its
other tables follow.

## What changed

Each component remembers the change tick it was added at and the one it was last changed
at. Each system of a schedule runs at a tick of its own. A system sees changes since its
previous run, including writes made between schedule runs. Ticks are 64 bits and never wrap.

- `changed::<C>()` and `added::<C>()` narrow a query down to the entities whose `C` changed
  (or was added) since then; `Mut::is_changed()`, `Mut::is_added()`, the `Ref<T>` term,
  `world.is_changed::<C>(e)` and `world.is_added::<C>(e)` ask about one. Outside a schedule
  everything counts as changed.
- `removed::<C>(&mut cursor)` gives the entities that lost their `C`, by `remove` or by
  being despawned, which the cursor has not seen. They are kept for two calls of
  `update_messages()`, as messages are. A world not driven by a `Runner` calls
  `update_messages()` itself, or keeps them all.
- `resource_mut::<T>()` counts as changing the resource; `edit_resource::<T, R>(visit)`
  marks it only when it is written. Sending and reading messages does not mark their
  resource changed.

## Relationships

A relationship is a component on a *source* entity naming a *target*, kept in step with a
component on the target that lists its sources, as Bevy's relationships are. Implement
`Relationship` for the source component:

```rust
#[copy]
struct Likes { whom: Entity }
struct LikedBy { list: Vec<Entity> }

impl Relationship for Likes {
    type Target = LikedBy;
    fn target(&self) -> Entity { self.whom }
    fn to(target: Entity) -> Likes { Likes { whom: target } }
    fn sources(target: &LikedBy) -> [Entity] { target.list.as_slice() }
    fn sources_mut(target: &mut LikedBy) -> &mut Vec<Entity> { &mut target.list }
    fn collection(sources: Vec<Entity>) -> LikedBy { LikedBy { list: sources } }
    fn linked() -> bool { false }        // despawning the target keeps the sources
}

world.relate::<Likes>(ada, cy);
world.sources::<Likes>(cy);              // [ada]
```

- `relate`, `unrelate`, `target`, `sources`, `for_each_source`, `related_below` (every
  entity below, nearest first) and `related_root` work for every relationship.
- `linked()` (despawning a target despawns its sources) is the default; `acyclic()`
  refuses a chain that comes back round, and `reflexive()` allows an entity as its own
  target.
- Neither component can be inserted, removed or written by other means. Despawning either
  side updates the other.

### Parents and children

`ChildOf` and `Children` are the hierarchy relationship: linked and acyclic.
`set_parent(child, parent)` (or `add_child(parent, child)`) and `remove_parent(child)`
relate and unrelate; `parent(e)`, `children(e)`, `descendants(e)` and `root(e)` walk the
tree. `children(e)` returns an owned snapshot in sibling order.

`propagate::<L, G>(world, root, compose)` carries a transform down the tree: every entity
with an `L` gets a `G`, `root(l)` at the top and `compose(parent's g, l)` below:

```rust
propagate::<Local, Global>(
    &mut world,
    |local: &Local| Global { matrix: local.matrix() },
    |parent: &Global, local: &Local| Global { matrix: parent.matrix * local.matrix() },
);
```

Only what changed since the calling system last ran is carried down: the trees below
entities whose `L` changed or that gained or lost a parent. A `G` is marked changed only
when its value changes. Outside a schedule everything counts as changed.

`Name` is a component with a name for tools and logs.

## The registry

`register::<T>()` lets the world reach the components of a `#[reflect]` type by
description, and `register_resource::<T>()` a resource; `ChildOf`, `Children` and `Name` are
registered from the start. Tools, saves, the network and scripts then work from a type's
number (`type_id::<T>()`) or name without knowing the type:

- `registrations()`, `registration(id)` and `registration_named("Health")` (or
  `"game::Health"`) give a type's `TypeInfo`. `component_ids(e)` lists what an entity has.
- `with_reflected(e, id, visit)` passes a registered component to a read callback.
  `edit_reflected(e, id, visit)` passes it to an edit callback whose Boolean return value
  says whether to mark a change. Both report whether the component exists. Use
  `insert_reflected` and `remove_reflected` for structural edits, and
  `reflect_resource_mut` with `mark_resource_changed` for resources.
- `save(entities, named)` writes entities and their registered components as MessagePack
  (an array of `[entity bits, {type path: component}]`, components as `rmp_serde` writes
  them, by position or, when `named`, by field name). `load(bytes)` spawns new entities for
  them and changes every `Entity` inside their components to the new ones with
  `map_entities`, which the network needs as well. It validates remapped parent links and
  rebuilds child lists in saved sibling order.

```rust
world.register::<Health>();
let mut party = world.descendants(player);
party.insert(0, player);
let bytes = world.save(party.as_slice(), true)?;
let copies = other.load(bytes.as_slice())?;
```

`vendor/world_imgui` shows a world in Dear ImGui with this: the entity tree, the
registered components of the one picked as editors, and the storage from `stats()`.

## Observers and hooks

An observer is a closure run the moment an event is triggered, as Bevy's observers are:

```rust
struct Hit { damage: i32 }
struct Died {}

world.observe(|w: &mut World, hit: &On<Hit>| {
    let target = hit.entity();
    let died = w.edit_component::<Health, bool>(target, |hp| -> bool {
        hp.hp -= hit.damage;
        hp.hp <= 0
    }).unwrap_or(false);
    if died {
        w.trigger_on(target, Died {});
    }
});
world.trigger_on(enemy, Hit { damage: 3 });
```

- `observe::<E>(observer)` runs for every `E`; `observe_entity::<E>(e, observer)` only for
  those triggered on `e`, and goes when `e` is despawned. `unobserve(id)` stops one, and
  `observer_run_if(id, condition)` runs one only when a run condition says yes.
- `trigger(event)` runs the world's observers of its type now; `trigger_on(e, event)` runs
  `e`'s own and then the world's. An `On<E>` reads as the event, and `entity()` /
  `target()` say which entity it was triggered on. Observers may trigger events in turn,
  which run before the outer trigger returns; observers added while observers run hear
  the next trigger. `defer_trigger` and `defer_trigger_on` wait for `apply_deferred()`,
  for use inside a query.
- `trigger_propagating::<E, R>(e, event)` triggers on `e`, then on the entity its `R`
  names (a child's parent, for `ChildOf`), and so on, until an observer calls
  `stop_propagation()`; `origin()` is the first entity.
- Hooks run when components come and go, as Bevy's component hooks do:
  `on_add::<C>(|w, e| ..)` when an entity gets its first `C`, `on_insert::<C>` each time
  it is given one, `on_replace::<C>` before one is replaced or removed, `on_remove::<C>`
  when it loses it (by `remove` or by being despawned) and `on_despawn::<C>` when an entity
  with one is despawned, while it still has it. Hooks may act on unrelated entities. A hook
  that registers another hook makes it visible after dispatch finishes. Re-entering the
  same component transition or despawning an entity again from its own hook panics.
- Observers hear the same moments with `observe_add::<C>`, `observe_insert`,
  `observe_replace` and `observe_remove` (events `OnAdd<C>` and the others), and
  `Despawned` is triggered on each entity as it is despawned.

## Disabled entities

`disable(e)` gives an entity a `Disabled`, which leaves it out of every query, as Bevy's
entity pools do; `enable(e)` lets it back. A query sees disabled entities when it names
`Disabled` itself (`Query::<(Read<Hp>, Read<Disabled>)>::new()` or `with::<Disabled>()`),
or when it uses `with_disabled()`. Point lookups see disabled entities as usual.

## Resources and messages

A resource is the one value of a type the whole world has: `insert_resource(v)`,
`resource::<T>()` (which panics when there is none), `resource_mut`, `edit_resource`,
`get_resource`, `resource_or_insert_with` and `remove_resource`.

A message is a value sent for whoever wants it: `send(m)` adds one, and
`read::<T>(&mut cursor)` gives a reader the ones it has not seen. Messages are kept for two
calls of `update_messages()`, which a game makes once a frame, so a reader that looks once a
frame sees every one, whether it runs before or after the sender. A `Runner` makes the call
at the start of a frame, but only once a fixed tick has run since the last one, as Bevy
does: when frames come faster than ticks, a system of a fixed stage still sees what a
frame's system sent. `messages::<T>()` is the
whole `Messages<T>`: `iter()`, `iter_new()` and `clear()`.

## Systems and schedules

A system is anything of the type `|&mut World| -> ()`: a closure, or a function
`fn movement(w: &mut World)`. A `Schedule` runs systems in an order:

```rust
let mut schedule = Schedule::new();
schedule.add("read input", read_input).in_set("input");
schedule.add("move", movement).in_set("simulation").run_if(in_state(Mode::Playing));
schedule.add("collide", collisions).in_set("simulation").after("move");
schedule.add("draw", draw);
schedule.chain(["input", "simulation"].as_slice());
schedule.set("simulation").run_if(resource_exists::<Level>());
schedule.run(&mut world);
```

- Systems run in the order they were added, except where `after(name)`, `before(name)`,
  `chain([names])` and the same on sets (`schedule.set(name).after(..)`) say otherwise. A
  name stands for a system or for every system of a set. A cycle is a panic that names the
  systems in it. `remove(name)` takes a system out.
- `run_if(condition)` runs a system only when the condition says yes, and a set's
  conditions are asked once a run for all its systems. Conditions are closures
  `|&mut World| -> bool`; there are `resource_exists`, `resource_changed`, `resource_added`,
  `on_message`, `in_state`, `state_changed`, `run_once`, `not`, `and` and `or`.
- After each system the changes it deferred are made, so the next system sees them;
  `set_deferred_at_end(true)` makes them once, after the last system.
- Each system runs at a change tick of its own: `world.resource_changed::<T>()` in a system
  says whether the resource changed since that system last ran.
- `world.set_system_spans(Some(SystemSpans { begin, end }))` has every schedule call
  `begin(name)` before a system runs and `end(name)` after its deferred changes are made, so
  a profiler can time each system: a Tracy zone a system, say (`vendor/tracy`). Systems a
  condition skips get no span; `None` stops the calls.

### What systems touch

A system can say what it touches: `reads::<T>()`, `writes::<T>()`, `reads_resource::<T>()`,
`writes_resource::<T>()`, or `exclusive()`. `add_query(name, query, visit)` adds a system
that visits a query's rows and says so from its terms.

- While a system that said what it touches runs, reading or writing a component or
  resource it did not name panics, naming the system. Structural changes are not checked,
  and hooks and observers answer to no system's declaration.
- `schedule.ambiguities()` lists the pairs of such systems that touch what the other
  writes but are in no order: what could differ from run to run.

### Parallel systems

`query.par_for_each(world, pool, visit)` visits a query's rows on the threads of a
`core::thread::Pool` and the calling one. The callback is a `sync` closure; it reads what it
captured, counts in an `Atomic`, and queues changes and messages through its `ParWorld`.
They are made at the next `apply_deferred`, in the order of the rows, whatever the number of
threads, so the outcome does not depend on it. `par_for_each_reading` names other
components the callback may read.

`schedule.add_par(name, query, visit)` adds a system that does the same. With
`schedule.set_pool(Some(pool))` (or `runner.set_threads(n)`), parallel systems that are
next to each other in the order, in no order with each other and touching nothing the
others write, also run side by side, and their changes are made after the last of them in
the order the systems were added. Systems added with `add` run alone, between them.

## The runner

A `Runner` is a world with the schedules of a frame, after Bevy's `App`:

```rust
let mut game = Runner::new();
game.set_fixed_hz(60.0);
game.add_state(Mode::Menu);
game.add(Stage::Startup, "load", load_level);
game.add(Stage::FixedUpdate, "simulate", simulate).run_if(in_state(Mode::Playing));
game.add(Stage::Update, "animate", animate);
game.on_enter(Mode::Playing, "spawn player", spawn_player);
game.on_exit(Mode::Playing, "clean up", clean_up);
loop {
    game.update();          // or update_by(dt) on a server or in a test
}
```

- The startup stages (`PreStartup`, `Startup`, `PostStartup`) run once, then the first
  states are entered. Each frame updates the messages (if a fixed tick ran since they
  were last updated) and runs `First`, `PreUpdate`, the
  state transitions, the fixed stages (`FixedFirst` to `FixedLast`) as many times as the
  fixed clock says, `Update`, `PostUpdate` and `Last`.
- The `Time` resource has the frame's clock and the fixed one: `delta()` and `elapsed()`
  are the fixed step and the fixed time while a fixed stage runs. `overstep_fraction()` is
  how far the time left over is to the next tick, to draw between ticks. At most 8 ticks
  run in a frame (`set_max_fixed_steps`); time beyond them is dropped.
- A state is a resource `State<S>`: `set(next)` asks for a change, which the next
  transition makes, running the `on_exit` systems of the old state and the `on_enter`
  systems of the new one. A state entered on the way in to another goes on in the same
  frame. `in_state(s)` and `state_changed::<S>()` are run conditions.
- `add_sub_state(parent, initial)` adds a state that exists only while its parent state is
  `parent` (Bevy's sub-states): its `State` resource is put in at `initial`, running its
  `on_enter` systems, when the parent enters `parent`, and taken away, running its
  `on_exit` systems, when the parent leaves it. The parent's transition runs first both
  ways.
- `set_threads(n)` runs the parallel systems of every stage on a pool of `n` threads.

The runner is not ebegine's `App`: it runs no window. A game on ebegine calls
`runner.update()` from its frame callback.

## How it is kept

Each component type has a table, made the first time an entity gets one: the components
packed together with their entities, and a sparse index from an entity's slot to its place,
in pages of 256 made as needed. Getting, inserting and removing a component take constant
time. Removing moves the table’s last component into the hole; a table a group owns keeps
the group's rows first. Each entity tracks which tables contain it, so despawning visits
only those tables. Next to each component the table keeps the tick it was added at and the
tick it was last changed at, and a log of the entities that lost one.

`world.stats()` reports the tables (their sizes, bytes, and whether a group owns them or
hooks watch them), groups, observers, relationships and pending changes.

Query loops are written so that the common case (every term at the same row of its table)
costs no call. Builds made with the LLVM backend (`ebe build --release --backend llvm`)
run query-heavy code several times faster than the default Cranelift backend; see
[`benchmarks/ecs`](../../benchmarks/ecs/README.md).

Making and running a query allocates nothing, so a system can build its query anew every
tick. The terms are described on the stack when it runs (a term named twice, or a
hierarchy component written, panics there), up to eight filters are kept in place, and a
run's plan of tables is filled in place. A query with a `changed` or `added` filter that
nothing passed stops before any of that. The test `a_query_run_allocates_nothing` keeps it
so. What a call site does allocate is the callback's captures: a closure that captures
variables moves them to the heap where it is made, which costs more than the query's own
set-up (`small_queries` in the benchmarks). A callback that only writes through its terms
or a resource captures nothing.
