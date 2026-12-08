# collide2d for Ebe

Collision for 2D games that move their own bodies, written in Ebe with no dependencies
beyond `core`: circles, capsules and boxes in a `Space`, the bodies each sensor touches every
step, and ray casts, shape casts and overlap queries. It does what avian2d does for a game
whose bodies are all kinematic or static: there is no solver, and nothing is pushed apart.

```toml
[dependencies]
collide2d = { path = "../../vendor/collide2d" }
```

```rust
use collide2d::{BodyDesc, Filter, Layers, Shape, Space};

const DEFAULT: u32 = 1;
const HITTABLE: u32 = 2;
const ATTACK: u32 = 4;

let mut space = Space::new(32.0);
let enemy = space.add(BodyDesc::new(Shape::circle(8.0)).at(Vec2::new(40.0, 0.0))
    .layers(Layers::new(HITTABLE, ATTACK)).user(entity.to_bits()));
let bullet = space.add(BodyDesc::new(Shape::circle(3.0)).layers(Layers::new(ATTACK, HITTABLE)).sensor());

// each fixed step, after moving the bodies:
space.set_position(bullet, bullet_position);
space.step();
for hit in space.colliding(bullet).iter() {
    damage(Entity::from_bits(space.user(*hit)));
}
```

[`examples/volley`](examples/volley/main.ebe) fires bullets at a row of enemies
with it, without a window: a ray cast for the line of fire, sensors for the bullets.

## Bodies

- `Shape::circle(r)`, `Shape::capsule(radius, length)` (upright, as avian's
  `Collider::capsule`), `Shape::capsule_endpoints(radius, a, b)` and `Shape::rect(w, h)`
  (kept upright whatever the body's rotation).
- `BodyDesc::new(shape)` with `at(position)`, `turned(angle)`, `layers(Layers::new(member,
  filter))`, `sensor()`, `collecting()` and `user(bits)`; `space.add(desc)` gives a `BodyId`.
- `set_position`, `set_transform`, `set_shape`, `set_layers`, `set_enabled` (taken out of
  contacts and queries, as a pool disables an entity) and `remove`.
- Two bodies meet when each one's filters have a bit of the other's memberships, as avian's
  `CollisionLayers`.

## Contacts

`step()` finds, for each sensor and each body made `collecting()`, the bodies it overlaps:
`colliding(body)` lists them, as avian's `CollidingEntities`, and `events()` gives a
`Contact` for every pair that started or stopped touching (once a pair). `overlaps(a, b)`
and `distance(a, b)` ask about two bodies now, whatever their layers.

## Queries

A `Filter` picks the bodies a query may find: `Filter::mask(layers)` (members of those
layers, as avian's `SpatialQueryFilter::from_mask`), `excluding(body)` and
`without_sensors()`.

- `cast_ray(origin, direction, max, &filter)` and `cast_ray_where(.., |body| ..)` give the
  first `RayHit` (body, distance, point, normal); a ray starting inside a body meets it at 0.
- `cast_shape(shape, origin, rotation, direction, max, &filter)` gives the first `ShapeHit`
  of a shape moved along a line.
- `intersections(shape, position, rotation, &filter)` and `point(p, &filter)` list the
  bodies there.

## How it is found

A uniform grid, rebuilt when bodies moved: a counting sort into the rectangle of cells the
bodies cover, or sorted cells when they are spread too far apart for that, plus a list of
bodies too big for cells. Give `Space::new` a cell about the size of the common bodies.
7,000 moving bodies (2,000 of them sensors) take about 3 ms a step built with Cranelift on
an M-series Mac.
