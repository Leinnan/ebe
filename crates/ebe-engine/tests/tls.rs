//! `vendor/tls`: encrypted connections over OpenSSL, and `https:` and `wss:` URLs through
//! it. The certificates in `tests/fixtures/tls` are a test authority's, valid until 2126:
//! `server.pem` is for `localhost`, `127.0.0.1` and `::1`; `untrusted.pem` signs itself.

mod common;

use common::{Workspace, run_workspace};
use std::path::PathBuf;

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

/// Run `main` in a project that depends on `vendor/tls`. `FIXTURES` in it stands for the
/// directory of the test certificates.
fn run_tls(main: &str) -> common::Output {
    let manifest = format!(
        "[package]\nname = \"app\"\n\n[dependencies]\ntls = {{ path = '{}' }}\n",
        repo("vendor/tls").display()
    );
    let fixtures = repo("crates/ebe-engine/tests/fixtures/tls");
    // inside a string literal of Ebe, where `\` starts an escape; Windows takes `/` as well
    let main = main.replace("FIXTURES", &fixtures.display().to_string().replace('\\', "/"));
    let ws = Workspace::with_manifest(&manifest, &[("src/main.ebe", &main)]);
    run_workspace(&ws)
}

#[test]
fn connections_are_encrypted_and_certificates_checked() {
    let out = run_tls(
        r#"
use core::io;
use core::io::{BufRead, BufReader, Read, Write};
use core::net::{TcpListener, TcpStream};
use core::thread;
use tls;

/// Accept `count` connections and answer one line on each; say how each went.
fn serve(listener: TcpListener, acceptor: tls::Acceptor, count: i32) -> String {
    let mut log = String::new();
    for _ in 0..count {
        let stream = listener.accept().unwrap();
        match acceptor.accept(stream) {
            Ok(secure) => {
                let mut connection = BufReader::new(secure);
                match connection.read_line() {
                    Ok(Some(line)) => {
                        let reply = format("secure {}\n", line);
                        connection.write_str(reply.as_str()).unwrap();
                        connection.get_mut().shutdown().unwrap();
                        log.push_str("served ");
                    }
                    _ => log.push_str("no line "),
                }
            }
            Err(_) => log.push_str("refused "),
        }
    }
    log
}

fn main() -> Result<(), io::Error> {
    let acceptor = tls::Acceptor::from_pem("FIXTURES/server.pem", "FIXTURES/server.key")?;
    let listener = TcpListener::bind("127.0.0.1", 0)?;
    let port = listener.port();
    let server = thread::spawn_with((listener, acceptor), |pair| {
        let (listener, acceptor) = pair;
        serve(listener, acceptor, 5)
    });
    let trusting = tls::Connector::trusting("FIXTURES/ca.pem")?;

    let mut stream = trusting.connect("localhost", port)?;
    println("{}", stream.version());
    stream.write_str("by name\n")?;
    println("{}", stream.read_to_string()?.trim());

    // an address is checked against the addresses in the certificate
    let mut by_number = trusting.connect("127.0.0.1", port)?;
    by_number.write_str("by number\n")?;
    println("{}", by_number.read_to_string()?.trim());

    // a name the certificate is not for
    let tcp = TcpStream::connect("127.0.0.1", port)?;
    println("{}", trusting.wrap(tcp, "example.com").err().unwrap());

    // the system does not trust the test authority
    println("{}", tls::Connector::new()?.connect("localhost", port).err().unwrap());

    // a large exchange crosses many records
    let mut big = trusting.connect("localhost", port)?;
    let line = "x".repeat(100000);
    big.write_str(format("{}\n", line).as_str())?;
    println("{}", big.read_to_string()?.trim().len());
    println("{}", server.join());

    println("{}", tls::Acceptor::from_pem("FIXTURES/server.pem", "FIXTURES/untrusted.key").err().unwrap().detail.contains("private key"));
    println("{}", tls::Connector::trusting("FIXTURES/missing.pem").is_err());

    // a client that does not trust a server that signs itself
    let untrusted = tls::Acceptor::from_pem("FIXTURES/untrusted.pem", "FIXTURES/untrusted.key")?;
    let listener = TcpListener::bind("127.0.0.1", 0)?;
    let port = listener.port();
    let server = thread::spawn_with((listener, untrusted), |pair| {
        let (listener, acceptor) = pair;
        serve(listener, acceptor, 1)
    });
    println("{}", trusting.connect("localhost", port).err().unwrap());
    println("{}", server.join());
    Ok(())
}
"#,
    );
    assert_eq!(
        out.stdout,
        "TLSv1.3\nsecure by name\nsecure by number\n\
         example.com: the certificate is not trusted: hostname mismatch: invalid data\n\
         localhost: the certificate is not trusted: unable to get local issuer certificate: invalid data\n\
         100007\nserved served refused refused served \ntrue\ntrue\n\
         localhost: the certificate is not trusted: self-signed certificate: invalid data\nrefused \n",
        "{}",
        out.stderr
    );
}

#[test]
fn https_and_wss_go_through_the_connector() {
    let out = run_tls(
        r#"
use core::http;
use core::http::{Client, Limits, Request, Response};
use core::http::ws;
use core::http::ws::Message;
use core::net::TcpListener;
use core::thread;
use tls;

fn main() -> Result<(), http::Error> {
    let acceptor = tls::Acceptor::from_pem("FIXTURES/server.pem", "FIXTURES/server.key")?;
    let listener = TcpListener::bind("127.0.0.1", 0)?;
    let port = listener.port();
    // an HTTPS server: TLS on each connection, then HTTP over it; a WebSocket at /socket
    thread::spawn_with((listener, acceptor), |pair| {
        let (listener, acceptor) = pair;
        loop {
            let stream = match listener.accept() {
                Ok(stream) => stream,
                Err(_) => return,
            };
            let secure = match acceptor.accept(stream) {
                Ok(secure) => secure,
                Err(_) => continue,
            };
            let mut connection = core::io::BufReader::new(secure);
            let head = match http::read_request_head(&mut connection, Limits::standard()) {
                Ok(Some(head)) => head,
                _ => continue,
            };
            if head.target.as_str() == "/socket" {
                let mut socket = ws::accept_head(connection, &head).unwrap();
                while let Ok(Some(Message::Text(text))) = socket.recv() {
                    socket.send_text(format("wss echo {}", text).as_str()).unwrap();
                }
                continue;
            }
            let response = Response::text(200, format("https {} {}", head.method, head.target).as_str());
            let _ = http::write_response(&mut connection, &response, false, false);
        }
    }).detach();

    let connector = tls::HttpsConnector::with(tls::Connector::trusting("FIXTURES/ca.pem")?);
    let client = Client::new().connector(connector);
    let page = client.get(format("https://localhost:{}/page?a=1", port).as_str())?;
    println("{} {}", page.status, page.text_body()?);
    let posted = client.send(Request::post(format("https://127.0.0.1:{}/form", port).as_str())?.body_str("x"))?;
    println("{}", posted.text_body()?);
    // the client's own connector knows no TLS
    println("{}", http::get(format("https://localhost:{}/", port).as_str()).err().unwrap());
    // and one that trusts only the system refuses the test authority
    let strict = Client::new().connector(tls::https()?);
    println("{}", strict.get(format("https://localhost:{}/", port).as_str()).err().unwrap());

    let wss = tls::HttpsConnector::with(tls::Connector::trusting("FIXTURES/ca.pem")?);
    let mut socket = ws::connect_with(format("wss://localhost:{}/socket", port).as_str(), &wss)?;
    socket.send_text("hello")?;
    if let Some(Message::Text(text)) = socket.recv()? {
        println("{}", text);
    }
    socket.close(ws::NORMAL, "")?;
    Ok(())
}
"#,
    );
    assert_eq!(
        out.stdout,
        "200 https GET /page?a=1\nhttps POST /form\n\
         not supported: https needs a connector that speaks TLS, such as `tls::https()` of vendor/tls\n\
         localhost: the certificate is not trusted: unable to get local issuer certificate: invalid data\n\
         wss echo hello\n",
        "{}",
        out.stderr
    );
}

/// Talks to servers on the internet, so it runs only with `EBE_NET_TESTS=1`.
#[test]
fn https_on_the_internet() {
    if std::env::var("EBE_NET_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set EBE_NET_TESTS=1 to run");
        return;
    }
    let out = run_tls(
        r#"
use core::http;
use core::http::Client;
use tls;

fn main() -> Result<(), http::Error> {
    let client = Client::new().connector(tls::https()?);
    let page = client.get("https://example.com/")?;
    println("{} {}", page.status, page.text_body()?.contains("Example Domain"));
    match client.get("https://expired.badssl.com/") {
        Ok(_) => println("accepted"),
        // the certificate is refused; the site also resets connections now and then
        Err(_) => println("refused"),
    }
    Ok(())
}
"#,
    );
    assert_eq!(out.stdout, "200 true\nrefused\n", "{}", out.stderr);
}
