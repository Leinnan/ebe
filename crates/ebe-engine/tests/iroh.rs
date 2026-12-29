//! `vendor/iroh`: iroh's C library, built from Rust source, under a safe API like the Rust
//! crate's.
//!
//! The tests that build a program with the package are ignored: the first build compiles
//! iroh with cargo, which takes a minute or more. Run them with a shared target directory:
//! `EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe-engine --test iroh -- --ignored`
//! (`just test-vendor` does). They talk over loopback with relays and discovery off, so they
//! need no internet; `EBE_NET_TESTS=1` adds one that goes through iroh's public relays.

mod common;

use std::path::PathBuf;

use common::{Workspace, run_workspace, run_workspace_with};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// The names of the functions `irohnet.h` declares: a line with the name followed by ` (`.
fn header_functions() -> Vec<String> {
    let header = read("vendor/iroh/native/iroh-c-ffi/irohnet.h");
    let mut names: Vec<String> = header
        .lines()
        .filter_map(|line| line.split_once(" ("))
        .map(|(name, _)| name)
        .filter(|name| {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .map(str::to_string)
        .collect();
    names.sort();
    names
}

/// The functions `iroh::sys` declares.
fn bound_functions() -> Vec<String> {
    let sys = read("vendor/iroh/src/sys/sys.ebe");
    let mut names: Vec<String> = sys
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub fn "))
        .filter_map(|rest| rest.split_once('('))
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn every_function_of_the_header_is_declared() {
    let header = header_functions();
    assert!(header.len() >= 80, "{header:?}");
    assert_eq!(bound_functions(), header);
}

/// A manifest for a program that depends on the iroh package.
fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\niroh = {{ path = '{}' }}\n",
        repo("vendor/iroh").display()
    )
}

/// The structs of `iroh::sys`, with their fields, as C names them.
const STRUCTS: &[(&str, &[&str])] = &[
    ("Vec_uint8_t", &["ptr", "len", "cap"]),
    ("slice_ref_uint8_t", &["ptr", "len"]),
    ("slice_mut_uint8_t", &["ptr", "len"]),
    ("PublicKey_t", &["key"]),
    ("Vec_Url_ptr_t", &["ptr", "len", "cap"]),
    ("Vec_SocketAddr_ptr_t", &["ptr", "len", "cap"]),
    ("EndpointAddr_t", &["id", "relay_urls", "ip_addrs"]),
    ("Vec_Vec_uint8_t", &["ptr", "len", "cap"]),
    ("EndpointConfig_t", &["relay_mode", "discovery_cfg", "alpn_protocols", "secret_key"]),
];

/// The structs of `iroh::sys` have the sizes, alignments and field offsets C gives them.
#[test]
#[ignore = "builds iroh with cargo"]
fn the_structs_are_laid_out_as_in_c() {
    let mut c = String::from(
        "#include <stdio.h>\n#include <stddef.h>\n#include \"irohnet.h\"\nint main(void) {\n",
    );
    let mut e = String::from(
        "use core::{alloc, dealloc};\nuse iroh::sys;\n\nfn main() {\n    unchecked {\n",
    );
    for (name, fields) in STRUCTS {
        c.push_str(&format!(
            "    printf(\"{name} %zu %zu\\n\", sizeof({name}), _Alignof({name}));\n"
        ));
        e.push_str(&format!("        println(\"{name} {{}} {{}}\", size_of::<sys::{name}>(), align_of::<sys::{name}>());\n"));
        e.push_str(&format!("        let p = alloc::<sys::{name}>(1);\n"));
        for field in *fields {
            c.push_str(&format!(
                "    printf(\"{name}.{field} %zu\\n\", offsetof({name}, {field}));\n"
            ));
            e.push_str(&format!("        println(\"{name}.{field} {{}}\", (&(*p).{field}) as *u8 as usize - p as usize);\n"));
        }
        e.push_str("        dealloc(p);\n");
    }
    c.push_str("    return 0;\n}\n");
    e.push_str("    }\n}\n");

    let dir = std::env::temp_dir().join(format!("ebe-iroh-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, c).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let out = std::process::Command::new(compiler)
        .arg("-I")
        .arg(repo("vendor/iroh/native/iroh-c-ffi"))
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let ws = Workspace::with_manifest(&manifest("layout"), &[("src/main.ebe", &e)]);
    let ebe = run_workspace(&ws);
    assert_eq!(ebe.code, 0, "{}", ebe.stderr);
    assert_eq!(ebe.stdout, c);
}

/// Two endpoints on this machine, with relays and discovery off: keys, tickets, streams both
/// ways and one way, `core::io` reads, limits and timeouts, datagrams, an endpoint that dials
/// while a thread of its own waits in `accept`, and `close` waking that thread.
const CORE: &str = r#"
use iroh;
use iroh::{Connection, Endpoint, PublicKey, RelayMode, SecretKey};
use iroh::ticket::EndpointTicket;
use core::io::{ErrorKind, Read, Write};
use core::thread;
use core::time::Duration;

const ECHO: str = "test/echo/0";
const OTHER: str = "test/other/0";

/// Accept connections until the endpoint closes, each on a thread of its own.
fn serve(endpoint: Endpoint) -> u32 {
    let mut served = 0;
    while let Some(incoming) = endpoint.accept() {
        let Ok(connection) = incoming.accept() else { continue };
        served += 1;
        thread::spawn_with(connection, |connection| handle(connection)).detach();
    }
    served
}

fn handle(connection: Connection) {
    if connection.alpn() == ECHO.bytes() {
        // echo each pair of streams until the connection goes
        while let Ok((mut send, mut recv)) = connection.accept_bi() {
            let Ok(data) = recv.read_to_end_limit(1 << 20) else { break };
            let _ = send.write_all(data.as_slice());
            let _ = send.finish();
        }
        return;
    }
    // OTHER: a stream's length comes back as a datagram, a datagram comes back reversed
    let mut recv = connection.accept_uni().unwrap();
    let data = recv.read_to_end_limit(1000).unwrap();
    connection.send_datagram(format("uni:{}", data.len()).as_str().bytes()).unwrap();
    let mut ping = connection.read_datagram().unwrap();
    ping.reverse();
    connection.send_datagram(ping.as_slice()).unwrap();
    let _ = connection.closed();
}

fn text(bytes: [u8]) -> String {
    String::from_utf8_lossy(bytes)
}

fn local(alpns: [str]) -> Endpoint {
    Endpoint::empty_builder(RelayMode::Disabled).alpns(alpns).bind().unwrap()
}

fn main() {
    // keys
    let key = SecretKey::generate();
    println("secret key read back: {}", SecretKey::parse(key.to_hex().as_str()).unwrap().public() == key.public());
    println("public key read back: {}", PublicKey::parse(format("{}", key.public()).as_str()).unwrap() == key.public());
    match PublicKey::parse("not a key") {
        Ok(_) => println("a bad key reads"),
        Err(e) => println("bad key: {}", e),
    }

    let server = Endpoint::empty_builder(RelayMode::Disabled).secret_key(key.clone()).alpns([ECHO, OTHER].as_slice()).bind().unwrap();
    println("id is the key's: {}", server.id() == key.public());
    let ticket = format("{}", EndpointTicket::new(server.addr()));
    let back = EndpointTicket::parse(ticket.as_str()).unwrap().endpoint_addr();
    println("ticket: {} {} {}", ticket.starts_with("endpoint"), back.id == server.id(), back.ip_addrs().len() == server.addr().ip_addrs().len());
    match EndpointTicket::parse("endpointnope") {
        Ok(_) => println("a bad ticket reads"),
        Err(e) => println("bad ticket: {}", e),
    }


    let worker = thread::spawn_with(server.clone(), |e| serve(e));
    let client = Endpoint::empty_builder(RelayMode::Disabled).bind().unwrap();
    let conn = client.connect(server.addr(), ECHO).unwrap();
    println("alpn: {}", text(conn.alpn()));

    let (mut send, mut recv) = conn.open_bi().unwrap();
    send.write_all("hello".bytes()).unwrap();
    send.finish().unwrap();
    println("echo: {}", text(recv.read_to_end_limit(100).unwrap().as_slice()));

    let (mut send, mut recv) = conn.open_bi().unwrap();
    send.write_all("0123456789".bytes()).unwrap();
    send.finish().unwrap();
    let mut four: [u8; 4] = [0; 4];
    recv.read_exact(four.as_mut_slice()).unwrap();
    println("read_exact: {} then {}", text(four.as_slice()), recv.read_to_string().unwrap());

    let (mut send, mut recv) = conn.open_bi().unwrap();
    send.write_all("longer than four".bytes()).unwrap();
    send.finish().unwrap();
    match recv.read_to_end_limit(4) {
        Ok(_) => println("the limit is not kept"),
        Err(e) => println("over the limit: {}", e),
    }

    // nothing comes back while the stream is not finished
    let (mut send, mut recv) = conn.open_bi().unwrap();
    send.write_all("x".bytes()).unwrap();
    recv.set_timeout(Some(Duration::from_millis(200)));
    let mut one: [u8; 1] = [0];
    match recv.read(one.as_mut_slice()) {
        Ok(n) => println("read {} with nothing sent", n),
        Err(e) => println("timed out: {}", e.is(ErrorKind::TimedOut)),
    }
    println("rtt under a second: {}", conn.rtt() < Duration::from_secs(1));

    // a stream one way, datagrams both ways
    let other = client.connect(server.addr(), OTHER).unwrap();
    println("datagrams: {}", other.max_datagram_size().is_some());
    let mut uni = other.open_uni().unwrap();
    uni.write_all("eight by".bytes()).unwrap();
    uni.finish().unwrap();
    println("{}", text(other.read_datagram_timeout(Duration::from_secs(5)).unwrap().as_slice()));
    other.send_datagram("ping".bytes()).unwrap();
    println("{}", text(other.read_datagram_timeout(Duration::from_secs(5)).unwrap().as_slice()));
    match other.read_datagram_timeout(Duration::from_millis(100)) {
        Ok(_) => println("a datagram from nowhere"),
        Err(e) => println("no datagram: {}", e),
    }
    other.close();

    // the server dials out while a thread of its own waits in accept
    let third = local([ECHO].as_slice());
    
    let third_worker = thread::spawn_with(third.clone(), |e| serve(e));
    let out = server.connect(third.addr(), ECHO).unwrap();
    let (mut send, mut recv) = out.open_bi().unwrap();
    send.write_all("both ways".bytes()).unwrap();
    send.finish().unwrap();
    println("dialing while accepting: {}", text(recv.read_to_end_limit(100).unwrap().as_slice()));
    out.close();

    // closing wakes the threads waiting in accept
    conn.close();
    client.close();
    match client.connect(server.addr(), ECHO) {
        Ok(_) => println("a closed endpoint dials"),
        Err(iroh::Error::Closed(_)) => println("a closed endpoint does not dial"),
        Err(e) => println("{}", e),
    }
    server.close();
    println("server served {}", worker.join());
    third.close();
    println("third served {}", third_worker.join());
}
"#;

#[test]
#[ignore = "builds iroh with cargo"]
fn endpoints_talk_over_loopback() {
    let ws = Workspace::with_manifest(&manifest("talk"), &[("src/main.ebe", CORE)]);
    let out = run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "secret key read back: true\n\
         public key read back: true\n\
         bad key: reading the public key `not a key`: not a valid key\n\
         id is the key's: true\n\
         ticket: true true true\n\
         bad ticket: reading the ticket `endpointnope`: not a valid address\n\
         alpn: test/echo/0\n\
         echo: hello\n\
         read_exact: 0123 then 456789\n\
         over the limit: reading a stream to its end (at most 4 bytes): reading failed\n\
         timed out: true\n\
         rtt under a second: true\n\
         datagrams: true\n\
         uni:8\n\
         gnip\n\
         no datagram: reading a datagram: timed out\n\
         dialing while accepting: both ways\n\
         a closed endpoint does not dial\n\
         server served 2\n\
         third served 1\n\
         "
    );
}

/// A router with three handlers on an endpoint bound with four ALPNs: each connection goes to
/// the handler of its ALPN, a handler's error goes to standard error, a connection with no
/// handler is closed, `shutdown` closes the endpoint and tells each handler once, and
/// dropping a router shuts it down.
const ROUTER: &str = r#"
use iroh::{Connection, Endpoint, RelayMode};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use core::io::Write;
use core::sync::{Arc, Atomic};

const ECHO: str = "test/echo/0";
const COUNT: str = "test/count/0";
const FAIL: str = "test/fail/0";
const UNROUTED: str = "test/unrouted/0";

/// Sends back what comes on a pair of streams.
struct Echo {
    shutdowns: Arc<Atomic<u32>>,
}

impl ProtocolHandler for Echo {
    fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let (mut send, mut recv) = connection.accept_bi()?;
        let data = recv.read_to_end_limit(1000)?;
        send.write_all(data.as_slice())?;
        send.finish()?;
        connection.closed()?;
        Ok(())
    }

    fn shutdown(&self) {
        self.shutdowns.fetch_add(1);
    }
}

/// Answers each connection with how many it has served, on a one-way stream.
struct Count {
    served: Atomic<u32>,
}

impl ProtocolHandler for Count {
    fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let n = self.served.fetch_add(1) + 1;
        let mut send = connection.open_uni()?;
        send.write_all(format("{}", n).as_str().bytes())?;
        send.finish()?;
        connection.closed()?;
        Ok(())
    }
}

/// Fails, with a reason of its own.
struct Fail {}

impl ProtocolHandler for Fail {
    fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        connection.close();
        Err(AcceptError::User(String::from("refusing on purpose")))
    }
}

fn echo(client: &Endpoint, server: &Endpoint, text: str) -> String {
    let conn = client.connect(server.addr(), ECHO).unwrap();
    let (mut send, mut recv) = conn.open_bi().unwrap();
    send.write_all(text.bytes()).unwrap();
    send.finish().unwrap();
    let back = String::from_utf8_lossy(recv.read_to_end_limit(1000).unwrap().as_slice());
    conn.close();
    back
}

fn count(client: &Endpoint, server: &Endpoint) -> String {
    let conn = client.connect(server.addr(), COUNT).unwrap();
    let mut recv = conn.accept_uni().unwrap();
    let n = String::from_utf8_lossy(recv.read_to_end_limit(100).unwrap().as_slice());
    conn.close();
    n
}

fn main() {
    let alpns = [ECHO, COUNT, FAIL, UNROUTED];
    let server = Endpoint::empty_builder(RelayMode::Disabled).alpns(alpns.as_slice()).bind().unwrap();
    let client = Endpoint::empty_builder(RelayMode::Disabled).bind().unwrap();

    match Router::builder(server.clone()).accept("test/missing/0", Fail {}).spawn() {
        Ok(_) => println("an ALPN the endpoint lacks is routed"),
        Err(e) => println("{}", e),
    }

    let shutdowns = Arc::new(Atomic::new(0));
    let router = Router::builder(server.clone())
        .accept(ECHO, Echo { shutdowns: shutdowns.share() })
        .accept(COUNT, Count { served: Atomic::new(0) })
        .accept(FAIL, Fail {})
        .spawn()
        .unwrap();
    println("echo: {}", echo(&client, &server, "routed"));
    println("count: {} {}", count(&client, &server), count(&client, &server));
    println("echo again: {}", echo(&client, &server, "still routed"));

    let failing = client.connect(server.addr(), FAIL).unwrap();
    println("failing handler closed it: {}", failing.closed().is_ok());
    let unrouted = client.connect(server.addr(), UNROUTED).unwrap();
    println("unrouted connection closed: {}", unrouted.closed().is_ok());

    router.shutdown();
    println("shut down: {} {} {}", router.is_shutdown(), router.endpoint().is_closed(), shutdowns.load());
    router.shutdown();
    println("shutting down twice: {}", shutdowns.load());
    match router.endpoint().connect(client.addr(), ECHO) {
        Ok(_) => println("the endpoint of a router that is shut down dials"),
        Err(e) => println("after shutdown: {}", e.to_io().kind == core::io::ErrorKind::NotConnected),
    }

    // dropping a router shuts it down
    let other = Endpoint::empty_builder(RelayMode::Disabled).alpn(ECHO).bind().unwrap();
    let dropped = Arc::new(Atomic::new(0));
    {
        let _router = Router::builder(other.clone()).accept(ECHO, Echo { shutdowns: dropped.share() }).spawn().unwrap();
        println("echo before the drop: {}", echo(&client, &other, "dropped soon"));
    }
    println("dropped: {} {}", other.is_closed(), dropped.load());
}
"#;

#[test]
#[ignore = "builds iroh with cargo"]
fn a_router_hands_connections_to_their_handlers() {
    let ws = Workspace::with_manifest(&manifest("routes"), &[("src/main.ebe", ROUTER)]);
    let out = run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stderr, "iroh router: `test/fail/0`: refusing on purpose\n");
    assert_eq!(
        out.stdout,
        "routing `test/missing/0`: the endpoint was not bound to accept this ALPN\n\
         echo: routed\n\
         count: 1 2\n\
         echo again: still routed\n\
         failing handler closed it: true\n\
         unrouted connection closed: true\n\
         shut down: true true 1\n\
         shutting down twice: 1\n\
         after shutdown: true\n\
         echo before the drop: dropped soon\n\
         dropped: true 1\n\
         "
    );
}

/// Two endpoints with iroh's usual settings, on n0's public relays: the server goes online,
/// and the client dials it with an address that holds only its id and relay, so that the
/// connection starts through the relay. Talks to the internet, so it runs only with
/// `EBE_NET_TESTS=1`.
#[test]
#[ignore = "builds iroh with cargo"]
fn endpoints_meet_through_a_relay() {
    if std::env::var("EBE_NET_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set EBE_NET_TESTS=1 to run");
        return;
    }
    let main = r#"
use iroh::{Connection, Endpoint, EndpointAddr, Error};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use core::io::Write;
use core::time::Duration;

const ECHO: str = "test/echo/0";

struct Echo {}

impl ProtocolHandler for Echo {
    fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let (mut send, mut recv) = connection.accept_bi()?;
        let data = recv.read_to_end_limit(1000)?;
        send.write_all(data.as_slice())?;
        send.finish()?;
        connection.closed()?;
        Ok(())
    }
}

fn main() -> Result<(), Error> {
    let server = Endpoint::builder().alpn(ECHO).bind()?;
    server.online_timeout(Duration::from_secs(60))?;
    let router = Router::builder(server.clone()).accept(ECHO, Echo {}).spawn()?;
    let found = server.addr();
    println("relays: {}", !found.relay_urls().is_empty());
    let mut addr = EndpointAddr::new(server.id());
    for url in found.relay_urls().iter() {
        addr = addr.with_relay_url(url.clone());
    }

    let client = Endpoint::bind()?;
    client.online_timeout(Duration::from_secs(60))?;
    let connection = client.connect(addr, ECHO)?;
    let (mut send, mut recv) = connection.open_bi()?;
    send.write_all("through the relay".bytes())?;
    send.finish()?;
    println("{}", String::from_utf8_lossy(recv.read_to_end_limit(1000)?.as_slice()));
    connection.close();
    router.shutdown();
    Ok(())
}
"#;
    let ws = Workspace::with_manifest(&manifest("relay"), &[("src/main.ebe", main)]);
    let out = run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "relays: true\nthrough the relay\n");
}

/// `vendor/netcode_box3d/examples/sleds`, a server and two clients in one process: it ends
/// with every Box3D world given back, so nothing is reported on standard error.
#[test]
#[ignore = "builds iroh with cargo"]
fn the_sleds_example_ends_with_nothing_left_allocated() {
    let mut manifest = String::from("[package]\nname = \"sleds\"\n\n[dependencies]\n");
    for package in ["box3d", "iroh", "netcode", "netcode_box3d", "netcode_iroh"] {
        manifest.push_str(&format!(
            "{package} = {{ path = '{}' }}\n",
            repo(&format!("vendor/{package}")).display()
        ));
    }
    let ws = Workspace::with_manifest(
        &manifest,
        &[("src/main.ebe", &read("vendor/netcode_box3d/examples/sleds/main.ebe"))],
    );
    let out = run_workspace_with(&ws, &["2"], "");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stderr, "");
    assert!(out.stdout.contains("datagrams sent"), "{}", out.stdout);
}
