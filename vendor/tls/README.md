# tls for Ebe

Encrypted connections (TLS 1.2 and 1.3) over [OpenSSL](https://www.openssl.org) 3, for
clients and for servers, and the `https:` and `wss:` URLs of `core::http`. A `Connector`
opens connections and checks the server's certificate against the authorities the system
trusts; an `Acceptor` encrypts the connections a server accepts.

```toml
[dependencies]
tls = { vendor = true }
```

## OpenSSL

This is the one package that does not build everything it needs: OpenSSL comes from the
system and is found with `pkg-config`, so its development files have to be installed
before the first build.

| System | Install |
|---|---|
| macOS | `brew install openssl@3` (the package looks in Homebrew's directory, which `pkg-config` does not know) |
| Debian, Ubuntu | `apt install libssl-dev pkg-config` |
| Fedora | `dnf install openssl-devel pkgconf-pkg-config` |
| Windows | `vcpkg install openssl pkgconf`, then set the `PKG_CONFIG` environment variable to vcpkg's `pkgconf.exe`; the package looks in `C:/vcpkg/installed/x64-windows` |

A build that does not find it stops with a message that names the library and repeats the
line above for the system. `PKG_CONFIG_PATH` works as usual for an OpenSSL installed
elsewhere. Builds run in the workspace daemon, which keeps the environment it was started
with: after installing OpenSSL or changing either variable, run `ebe daemon stop`.
`ebe check` and the editor never run `pkg-config`, so they work without OpenSSL.

## HTTPS and WSS

`core::http` speaks HTTP and leaves the connection to a connector. `tls::https()` is one
that encrypts `https:` and `wss:` URLs and leaves `http:` and `ws:` plain:

```rust
use core::http;
use tls;

let client = http::Client::new().connector(tls::https()?);
let page = client.get("https://example.com/")?;
println("{} {}", page.status, page.text_body()?);
```

`HttpsConnector::with(connector)` does the same with a `Connector` of your own, one that
trusts a private authority for instance.

## Clients

```rust
use core::io::{Read, Write};
use tls;

let connector = tls::Connector::new()?;                  // trusts what the system trusts
let mut stream = connector.connect("example.com", 443)?;
stream.write_all("GET / HTTP/1.0\r\nHost: example.com\r\n\r\n".bytes())?;
```

- `Connector::new()` trusts the certificate authorities of the system.
  `Connector::trusting(path)` trusts only those in a PEM file, for a private network or a
  test; `add_root_pem(path)` adds a file to either.
- `connect(host, port)` opens a TCP connection and encrypts it. `wrap(stream, host)`
  encrypts a connection that is open already; `host` is what the certificate must be for,
  a name or an IP address.
- A certificate that is not valid for the host, has expired, or is signed by nobody the
  connector trusts is an error of the handshake that says which. There is no switch to
  skip the check.

## Servers

```rust
use core::net::TcpListener;
use tls;

let acceptor = tls::Acceptor::from_pem("server.pem", "server.key")?;
let listener = TcpListener::bind("0.0.0.0", 8443)?;
let stream = listener.accept()?;
let mut secure = acceptor.accept(stream)?;               // the handshake happens here
```

`Acceptor::from_pem(certificates, private_key)` reads the certificate chain (the server's
own first, then those that signed it) and the private key from two PEM files, and checks
that they belong together. `accept(stream)` encrypts a connection a client opened. For
HTTPS, read requests from the encrypted stream with `http::serve_connection`, or with
`http::read_request_head` and `http::write_response`.

## Streams

Both sides get a `TlsStream<S>` over the connection `S` (a `TcpStream`, most often). It
reads and writes with the `Read` and `Write` traits of `core::io`, waiting or not as `S`
does. `version()` names the protocol the two sides settled on (`TLSv1.3`), `shutdown()`
says that nothing more will be sent, and `get_ref()` and `get_mut()` reach the connection
underneath, to set a timeout for instance. A `Connector` and an `Acceptor` can be shared
between threads.

## Example

`examples/fetch` is a small HTTP client for the command line, in the manner of curl:

```sh
cd vendor/tls
ebe run --example fetch -- https://example.com/
ebe run --example fetch -- -i -H "Accept: text/plain" http://localhost:8080/notes
ebe run --example fetch -- -o page.html https://example.com/
```

## Tests

The package's doc examples are compiled by `ebe test`. Handshakes between a client and a
server on this machine, with certificates made for the test, are in the repository's
`crates/ebe-engine/tests/tls.rs`.
