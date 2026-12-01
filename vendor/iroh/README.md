# iroh for Ebe

[iroh](https://iroh.computer) 1.0: QUIC connections between peers that dial each other by
public key. iroh finds the way through, a direct path where hole punching works and a relay
server where it does not, and encrypts everything end to end. This package is iroh's C
library, [`iroh-c-ffi`](https://github.com/n0-computer/iroh-c-ffi) 0.101.0, built from its
Rust source with the package, under an API shaped like the Rust crate's.

```toml
[dependencies]
iroh = { path = "../../vendor/iroh" }
```

```rust
use iroh::{Connection, Endpoint, Error};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::ticket::EndpointTicket;
use core::io::Write;

const ALPN: str = "iroh-example/echo/0";

struct Echo {}

impl ProtocolHandler for Echo {
    fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let (mut send, mut recv) = connection.accept_bi()?;
        let data = recv.read_to_end_limit(64 * 1024)?;
        send.write_all(data.as_slice())?;
        send.finish()?;
        connection.closed()?;
        Ok(())
    }
}

fn main() -> Result<(), Error> {
    // one side serves...
    let server = Endpoint::builder().alpn(ALPN).bind()?;
    server.online()?;
    let router = Router::builder(server.clone()).accept(ALPN, Echo {}).spawn()?;
    let ticket = format("{}", EndpointTicket::new(server.addr()));

    // ...and the other dials it by its ticket, from anywhere
    let client = Endpoint::bind()?;
    let connection = client.connect(EndpointTicket::parse(ticket.as_str())?.endpoint_addr(), ALPN)?;
    let (mut send, mut recv) = connection.open_bi()?;
    send.write_all("hello".bytes())?;
    send.finish()?;
    println("{}", String::from_utf8_lossy(recv.read_to_end_limit(1024)?.as_slice()));
    connection.close();
    router.shutdown();
    Ok(())
}
```

`examples/iroh-echo` is the same split into two programs: `ebe run -- accept` prints a
ticket, `ebe run -- connect <ticket>` dials it.

## Building

The package is built from the Rust sources in `native/iroh-c-ffi` the first time a project
that uses it is built, through `[native.desktop.cargo]` (see *Rust libraries through
`cargo`* in `docs/packages-and-native.md`). That needs Rust (https://rustup.rs) and, the
first time, the crates iroh depends on from crates.io; it takes a minute or more, and the
static library is about 75 MB (what a program keeps of it is much less). The system
libraries it needs are those `rustc` reports, so there is nothing else to install.
`EBE_CARGO_TARGET_DIR` names a target directory several projects share, so that each does not
build iroh anew. There is no browser build. The C library supports macOS on arm64, Linux on
x86-64 and Windows on x86-64; it is built and tested here on macOS and Linux, and on Windows
in CI.

## How the Rust API maps onto the C library

The C API is a set of blocking functions over opaque handles. The package wraps them so that
code reads like code for the Rust crate:

| Rust `iroh` | Here | |
|---|---|---|
| `Endpoint::builder(presets::N0).alpns(..).bind().await?` | `Endpoint::builder().alpn(..).bind()?` | Blocks instead of `.await`; `builder()` is the N0 preset (n0's relays and DNS discovery), `empty_builder(RelayMode)` has no discovery. |
| `.secret_key(k)`, `.relay_mode(..)`, `.bind_addr(..)` | the same | `RelayMode` is `Disabled` or `Default`: no custom relay maps. |
| `.address_lookup(..)` | `.discovery(Discovery::Off \| Dns \| Mdns \| All)` | The four choices the C library has. |
| `Endpoint: Clone`, `id()`, `addr()`, `online()` | the same, and `online_timeout(d)` | Clones share one endpoint. |
| `ep.connect(addr, alpn).await?` | `ep.connect(addr, alpn)?` | ALPNs are `str`. The address is an `EndpointAddr` (`EndpointAddr::new(id)` dials by id alone). |
| `ep.accept().await`, `incoming.await?` | `ep.accept()`, `incoming.accept()?` | The handshake is done when `accept` returns. |
| `ep.close().await` | `ep.close()` | Stops accepting (waking threads waiting in `accept`) and dialing; the endpoint closes gracefully when its last clone, connection and stream are gone. |
| `Connection` | `Connection` | Not `Clone`: share it with an `Arc`. Streams, datagrams, `rtt`, `alpn` as in Rust. |
| `conn.close(code, reason)`, `conn.closed().await` | `conn.close()`, `conn.closed()?` | Both take the connection. The code is always 0. |
| `SendStream::write_all`, `finish` | `core::io::Write`, `finish()` | `finish` takes the stream. `set_timeout` bounds writes. |
| `RecvStream::read`, `read_exact`, `read_to_end(limit)` | `core::io::Read`, `read_to_end_limit(limit)` | A read of 0 is the end; `set_timeout` gives `TimedOut`. |
| `SecretKey`, `PublicKey` / `EndpointId` | `SecretKey`, `PublicKey` | Text forms as the C library writes them (`to_hex`, `parse`). |
| `EndpointAddr`, `RelayUrl` | the same | Plain values; turned into C only to dial. |
| `iroh_tickets::endpoint::EndpointTicket` | `iroh::ticket::EndpointTicket` | |
| `iroh::protocol::{Router, ProtocolHandler, AcceptError}` | the same | A handler is a plain function on a thread of its own. The endpoint must be bound with the router's ALPNs. `shutdown` waits for running handlers. |
| `BindError`, `ConnectError`, ... | one `Error` | Says what was being done and the kind of failure. |

### What the C library leaves out

iroh's C API is smaller than the Rust crate's, and the package uses it as released (see
`native/VENDORED.md`). Missing for that reason:

- close codes and reasons, and the reason a connection ended;
- the id of the peer of an accepted connection, connection types and path watchers;
- stopping and resetting streams, stream priorities;
- custom relay maps, changing ALPNs after binding, refusing an incoming connection before
  its handshake, 0-RTT;
- error messages: an `Error` has the kind of failure, and the details go only to iroh's log
  (`iroh::enable_tracing()`, with `IROH_C_LOG=warn`).

A closed endpoint that is still held somewhere does not answer handshakes, so a peer that
dials it waits until its dial times out.

## Threads

Every call waits, as calls on `core::net` sockets do, and the C library guards each endpoint
and connection with a lock of its own, so threads may share them: one thread can wait in
`accept` while others dial, and several can use one connection. A router runs each
connection's handler on a thread of its own. The raw C API is in `iroh::sys`.
