# netcode for Ebe

Netcode for games where a server decides what happens and clients predict it, written in
Ebe with no native code. The model is the one Overwatch and Rocket League use, and that
lightyear gives Bevy games:

- The server simulates at a fixed rate (64 ticks a second, say) and sends snapshots of the
  world to every client 20 or so times a second.
- Each client runs its own ticks a little **ahead** of the server's, by about half a round
  trip plus a tick or two. It sends the input for each tick, several times over, so that
  the input arrives just before the server simulates that tick.
- A client **predicts** what it controls by simulating its inputs at once. When a snapshot
  disagrees with what it predicted for that tick, it **rolls back**: it puts the server's
  state in place and steps forward again with the inputs it kept.
- Everything else is shown a moment **in the past**, blended between two snapshots.

| Package | What it adds | Dependencies |
|---|---|---|
| `vendor/netcode` | transports, connections, messages, codec, ticks, inputs, snapshots, prediction | none |
| `vendor/netcode_box3d` | Box3D body states, snapshots of bodies, rollback of a world, correction blending | box3d |
| `vendor/netcode_iroh` | a transport on iroh's QUIC datagrams: connect by public key, through NATs | iroh |
| `vendor/netcode_world` | replication of a `vendor/world` World: components sent as they change, spawns and despawns, entity references remapped, predicted and interpolated roles, typed messages, a host client | world |

```toml
[dependencies]
netcode = { vendor = true }
netcode_box3d = { vendor = true }   # with Box3D
netcode_iroh = { vendor = true }     # over iroh
```

## Connections

`Server` and `Client` sit on any `Transport`: `UdpTransport`, `LoopbackNet` (peers in one
process, with made-up latency, jitter, loss and duplication, for tests and for a
listen-server's own player), `NullTransport` (no network: a game played alone), or
`netcode_iroh::IrohTransport`. Neither waits or starts a
thread. Once a frame you call `update(now)`, read `events()`, send, and call `flush(now)`,
with `now` the time in seconds.

```rust
let mut server = Server::new(Box::new(UdpTransport::bind("0.0.0.0", 7777)?), Config::named("my-game/1"));
loop {
    server.update(now);
    for e in server.events().into_iter() {
        match e {
            ServerEvent::Connected(id, hello) => { /* spawn a player */ }
            ServerEvent::Message(id, bytes) => { /* inputs */ }
            ServerEvent::Disconnected(id, reason) => { /* despawn */ }
        }
    }
    // simulate, then
    server.broadcast(Delivery::Unreliable, snapshot.as_slice())?;
    server.flush(now);
}
```

- `Delivery::Reliable` messages arrive once and in order, whatever their size: they are
  fragmented and sent again until acknowledged.
- `Delivery::Unreliable` ones are sent once and must fit a datagram (`max_unreliable()`,
  1175 bytes over UDP).
- `Config::named` turns a name into the protocol id, so two versions of a game never
  connect to each other.
- `stats()` gives the round trip, jitter, loss and bandwidth of a connection.
- `Config::with_passphrase("...")` keys a server: a client proves it has the same key by
  answering a challenge with an HMAC-SHA256 of it, so the passphrase never travels and a
  captured request cannot be replayed. A wrong key ends in `DisconnectReason::Unauthorized`.
  Packets are not encrypted.
- `silent_for(client, now)` tells how long a client has been quiet: a crashed player's
  ghost, which a rejoining player may replace.

## Lag compensation

A client aims at what it shows: other players and monsters a moment in the past. It sends
the tick it shows with its input (the low 16 bits), and the server judges the hit against
where the target was then: `History<S>` keeps a thing's states on the last ticks, and
`rewind_tick(now, view_tick, max)` reads the client's tick near the server's, across the
16-bit wrap, capped and never in the future (0 is the present, for a host's own player).
`netcode_world::ViewHistory<T>` keeps one for every entity with a component.

## Finding games on the network

A server's `Responder` answers a query on a known port, shared so that several games on
one machine each answer. A `Browser` broadcasts the query to `255.255.255.255`, to this
machine, and to each interface's own broadcast address, and collects the answers.
`LobbyInfo` is a common shape for what a server says about itself (name, port, players,
password, protocol, lobby, session, players away), as JSON; `new_session_id()` gives each
hosted run a number a returning player can recognize.

```rust
let mut responder = Responder::bind(5001, "MYGAME?")?;
responder.answer(info.to_json().as_str().bytes());     // once a frame, on the server

let mut browser = Browser::new(5001, "MYGAME?")?;
browser.ping();
for found in browser.poll() { let info = LobbyInfo::from_json(found.reply.as_slice())?; }
```

A broadcast does not reach every machine. An iPhone app needs Apple's multicast
entitlement to send or receive one, and some networks drop them. Let the player type the
host's address too. `local_addresses()` lists what a host shows to its players, and
`join_address("192.168.1.20", 7777)` reads what a player typed, with or without a port.

On a phone, an app also needs permission to use the network. An Android app lists
`android.permission.INTERNET` in `[metadata.android] permissions`. An Android host holds a
multicast lock while it waits for queries (`sdl3::receive_broadcasts`, with
`android.permission.CHANGE_WIFI_MULTICAST_STATE`). An iOS app gives
`NSLocalNetworkUsageDescription` in the property list that `[metadata.ios] plist` names.

## Game time

```rust
// client
ticks.add_time(frame_seconds * sync.time_scale());
while let Some(tick) = ticks.next() {
    sender.push(tick, read_controls());          // the input for tick + delay
    simulate(tick, sender.get(tick));
    predictor.record(tick, state);
    let mut w = Writer::new();
    sender.write(&mut w);                        // the last 6 inputs
    client.send(Delivery::Unreliable, w.bytes())?;
}

// server, for each input packet, and each tick
queue.read(&mut reader, ticks.tick())?;
let input = queue.take(tick);                    // the one sent for it, or the last again
// ... send queue.lead() back with the snapshots, for the client's sync.report()
```

When a snapshot for tick `t` arrives, `predictor.confirm(t, state)` says whether to roll
back. `vendor/netcode_box3d/examples/sleds` shows the whole loop with Box3D, and
`vendor/netcode/src/game_test.ebe` shows it without.

## Box3D

`netcode_box3d` handles whole worlds. On the server, a `Replicator` names bodies by
`NetId` and writes their states in snapshots (17 bytes for a body at rest, 29 for a
moving one) split to fit datagrams. On a client, a `Mirror` reads the snapshots:

- `Role::Interpolated` bodies (other players; make them kinematic) are placed each frame
  where the server had them a moment ago.
- The server's states of `Role::Predicted` bodies (the player's own, and what it pushes
  about) go to a `Rewinder`. The Rewinder records the client's bodies after every tick.
  When the server disagrees beyond a `Tolerance`, it puts them back to that tick for the
  game to step the world again.
- A `CorrectionBlend` hides the jump: what is drawn slides to the corrected place in 80
  to 250 ms depending on the distance, and snaps beyond 3 m.

Box3D steps the same way on every platform. A rewound body in the air steps again to the
bit, but contacts keep impulses from the steps before, which `BodyState` does not hold. A
body resting on something may therefore come out a fraction of a millimetre off, and the
tolerance absorbs that.

## Running the example

```sh
cd vendor/netcode_box3d
ebe run --example sleds                      # a server and two bots in one process, over a poor network
ebe run --example sleds -- serve 7777        # or across machines over UDP
ebe run --example sleds -- join 192.168.1.20:7777
ebe run --example sleds -- serve iroh        # or over iroh; it prints a ticket
ebe run --example sleds -- join <ticket>
```

## Tests

`ebe test` in each package directory. `cargo test -p ebe-engine --test ebe_suites` runs
those of `netcode` and `netcode_box3d`. `netcode_iroh`'s test builds iroh with cargo, so it is
ignored there:
`EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe-engine --test ebe_suites -- --ignored`.
