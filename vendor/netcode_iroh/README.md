# netcode_iroh for Ebe

A transport for [netcode](../netcode/README.md) over [iroh](../iroh/README.md): players
reach a server by its public key, from anywhere, through NATs where iroh can punch a hole
and through a relay where it cannot. The netcode protocol runs on QUIC datagrams, so it
behaves as it does over UDP; QUIC adds encryption, and its own congestion control under
netcode's.

```toml
[dependencies]
iroh = { vendor = true }
netcode = { vendor = true }
netcode_iroh = { vendor = true }
```

iroh is built from its Rust source with the package, which needs Rust (`cargo`) and takes
a minute the first time; see the iroh README.

```rust
use iroh::Endpoint;
use iroh::ticket::EndpointTicket;
use netcode::{Client, Config, Server};
use netcode_iroh::IrohTransport;

const ALPN: str = "my-game/1";

// the server
let endpoint = Endpoint::builder().alpn(ALPN).bind()?;
endpoint.online()?;
println("join with {}", EndpointTicket::new(endpoint.addr()));
let mut server = Server::new(Box::new(IrohTransport::listen(endpoint)), config);

// a client, given the ticket
let addr = EndpointTicket::parse(ticket)?.endpoint_addr();
let (transport, peer) = IrohTransport::connect(Endpoint::bind()?, addr, ALPN)?;
let mut client = Client::new(Box::new(transport), peer, config, name.bytes(), now);
```

From there on the game uses `netcode::Server` and `netcode::Client` as over UDP.

## What is in it

- `IrohTransport::listen(endpoint)` is a server's transport: it takes every connection
  made to the endpoint for the ALPNs it was bound with.
- `IrohTransport::connect(endpoint, addr, alpn)` is a client's: it connects, waits for the
  handshake, and gives the transport with the server's peer number.
- `peer_count()`, `is_open(peer)` and `rtt(peer)` (the round trip as QUIC measures it) say
  how the connections are; `dropped()` counts datagrams that were thrown away because too
  many waited to be read; `endpoint()` is the iroh endpoint.
- `IROH_MAX_DATAGRAM` (1100 bytes) is the largest datagram sent unless a connection says
  it takes less: what fits a QUIC packet on a path that carries 1280 bytes.

iroh's calls wait, so the transport reads each connection on a thread of its own, and a
server accepts on another; `recv` takes what they have read without waiting. Dropping the
transport closes its connections, and a server's endpoint.

## Example

`vendor/netcode_box3d/examples/sleds` plays over this transport:

```sh
cd vendor/netcode_box3d
ebe run --example sleds -- serve iroh        # prints a ticket
ebe run --example sleds -- join <ticket>
```

## Tests

`ebe test` in this directory connects a client and a server through two endpoints on this
machine. It builds iroh with cargo, so the repository's suite runs it only when asked:
`EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe-engine --test ebe_suites -- --ignored`.
