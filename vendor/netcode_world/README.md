# netcode_world

Replication of a [`vendor/world`](../world/README.md) World over
[`vendor/netcode`](../netcode/README.md), in the way lightyear (on bevy_replicon) does it
for Bevy: the server's world is the truth, and each client's world mirrors the part of it
the client is to see.

```toml
[dependencies]
netcode = { vendor = true }
netcode_world = { vendor = true }
world = { vendor = true }
```

## The protocol

Both sides build the same `Protocol`, in the same order. Its types must be `#[reflect]`:
values travel as `core::msgpack` writes them.

```rust
let protocol = Protocol::new("my-game/3")
    .component::<Health>()
    .component_once::<DoorId>()                     // sent once, never updated
    .component::<Pos>().predict::<Pos>(0.01).interpolate::<Pos>()
    .message::<ChatSay>(Delivery::Reliable)
    .message::<SoundCue>(Delivery::Unreliable);
let config = protocol.config();                     // its protocol id, for Server and Client
```

## The server

```rust
let mut net = NetServer::new(Server::new(Box::new(udp), config), protocol);
let player = world.spawn();
world.insert(player, Pos { .. });
world.insert(player, Replicate::predicted_by(client));
let wolf = world.spawn();
world.insert(wolf, Pos { .. });
world.insert(wolf, Replicate::interpolated());
loop {
    net.update(&mut world, now);                    // FromClient<T> messages go into world
    for e in net.events() { .. }                    // joins, leaves, the game's own bytes
    // systems
    if tick % 3 == 0 { net.replicate(&mut world, tick); }
    net.flush(now);
}
```

For each client the server remembers which component values it acknowledged, and each
snapshot carries what changed since then: a lost snapshot costs nothing, the next one has
the same changes. Spawns, despawns and removed components travel the same way. Entities
that do not fit a snapshot's datagram budget (`set_max_packets`) wait, the longest-waiting
first; a single value too large for a datagram goes reliably.

`Replicate::to(Target::Room(r))` with `join_room`/`leave_room` limits who gets an entity.

`set_visible(client, entity, false)` hides one entity from one client until it is shown
again. The client's copy is despawned, and nothing about it is sent. A game with fog of war
hides what a player cannot see, so that a changed client cannot show it either.

## A client

```rust
let mut net = NetClient::new(client, protocol, 1.0 / 60.0, 1.0 / 20.0);
net.update(&mut world, now);
if let Some(from) = net.take_rollback() { /* step the ticks after `from` again */ }
// each tick, after simulating what it predicts:
net.record(&world, tick);
// each frame:
net.interpolate(&mut world, now);
net.flush(now);                                     // acknowledgements go here
```

Each entity of the server's gets one in the client's world, with `Replicated` on it
(the server's entity and the role). An `Entity` inside a component or a message is
changed to the receiver's entity for it.

A corrected prediction would jump on the screen. `visual::<Pos>(&world, entity, now)`
returns the component to draw, which eases from the old value to the corrected one over
`set_correction(seconds, snap)`. It does so for components registered for both `predict` and
`interpolate`.

## The host client

A listen-server's player is the host client (`add_host`, `HOST`). It shares the server's
world, as lightyear's host client does: nothing is replicated to it, messages sent to it
go into the world as they are, and `host_send` gives the server a message from it.

## Lag compensation

`ViewHistory<T>` records a component of every entity each tick on the server;
`NetClient::view_tick()` is what a client sends with its input, and
`netcode::rewind_tick` turns it into the tick to judge the client's hit on.

```rust
poses.record(&mut world, tick);                     // each tick, after movement
let then = rewind_tick(tick, input.view_tick, 15);  // a client's swing
let pose = poses.at(victim, then);
```

## Tests

`ebe test` here; `cargo test -p ebe-engine --test ebe_suites` runs them with the other
vendor suites. `examples/arena` plays an arena.
