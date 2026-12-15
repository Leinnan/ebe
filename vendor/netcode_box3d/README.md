# netcode_box3d for Ebe

[Box3D](../box3d/README.md) bodies over [netcode](../netcode/README.md), for a game whose
server simulates the world and whose clients predict their own bodies and show the rest as
the server had them a moment ago. The netcode README explains the model (ticks, inputs,
snapshots, prediction and rollback); this package is the part that knows about bodies.

```toml
[dependencies]
box3d = { vendor = true }
netcode = { vendor = true }
netcode_box3d = { vendor = true }
```

## What is in it

| | |
|---|---|
| `write_state`, `read_state`, `quantize` | A `box3d::BodyState` in 17 bytes for a body at rest and up to 29 for a moving one: the position whole, the rotation in 4 bytes, the velocities rounded as a `StateFormat` says. `quantize` gives the state a client reads back. |
| `StateFormat` | The range and the bits of the velocities; `StateFormat::DEFAULT` to start with. |
| `Replicator` | On the server: names bodies by `NetId` (`add`, `add_with_id`, `remove`) and writes `snapshots(tick, header, max_bytes)` of them, split to fit datagrams. `quantize_bodies()` after a snapshot keeps the server's bodies exactly where clients read them. |
| `Mirror` | On a client: reads snapshots (`read_snapshot`). Bodies added as `Role::Interpolated` are placed each frame by `place_interpolated(now)` where the server had them a moment ago; the states of `Role::Predicted` bodies come back in the `Snapshot` for a `Rewinder`. |
| `Rewinder` | Keeps the states of the client's simulated bodies tick by tick (`track`, `record`). `confirm(tick, states)` compares them with the server's and, beyond a `Tolerance`, puts the bodies back to that tick and says from where to step the world again. `rollbacks()` and `take_worst_error()` say how prediction is doing. |
| `CorrectionBlend` | Hides the jump a rollback makes: call `before_rollback` and `after_rollback` around it and `update` each frame, and draw each body at `transform(body)`. The correction slides in over a fraction of a second, by `BlendTiers`, or snaps when it is far. |

## The client's loop

```rust
// for each snapshot the server sent
let snapshot = mirror.read_snapshot(&mut reader, now)?;
blend.before_rollback(rewinder.bodies());
if let Some(from) = rewinder.confirm(snapshot.tick, snapshot.predicted.as_slice()) {
    // the server disagreed: the bodies are back at `from`; step again with the inputs since
    let mut tick = from + 1;
    while tick < ticks.tick() {
        apply_inputs(sender.get(tick));
        world.step(step, 4);
        rewinder.record(tick);
        tick += 1;
    }
}
blend.after_rollback();

// each frame
mirror.place_interpolated(now);
blend.update(frame_seconds);
```

Make interpolated bodies kinematic, so that the client's own bodies run into them but
cannot push them. Track with the `Rewinder` the predicted bodies and whatever else the
client simulates that they push about.

A Box3D world is a handle: give it back with `World::destroy()` when the game is over, on
the server and on every client.

## Example

`examples/sleds` is the whole loop: sleds on a field with crates to push, a server at 64
ticks a second, bots for players, and what each client saw printed at the end.

```sh
cd vendor/netcode_box3d
ebe run --example sleds                      # a server and two bots in one process, over a poor network
ebe run --example sleds -- serve 7777        # or across machines over UDP
ebe run --example sleds -- join 192.168.1.20:7777
ebe run --example sleds -- serve iroh        # or over iroh; it prints a ticket
ebe run --example sleds -- join <ticket>
```

The example also uses `netcode_iroh`, which builds iroh from Rust source: that needs Rust
and takes a minute the first time.

## Tests

`ebe test` in this directory runs the package's tests (states, snapshots, interpolation,
rollback and blending against real Box3D worlds) and compiles its doc examples.
