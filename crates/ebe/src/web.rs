//! Serving a program built for the browser: its page, script, module and preloaded files.

use std::path::Path;

use tiny_http::{Header, Method, Response, Server};

use crate::doc;

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes())
        .expect("header names and values are plain text")
}

/// What a file Emscripten writes is, by its name.
fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Serve the directory `dir` on this machine until the process is stopped, and show `page`
/// in the browser when `open_browser`.
pub fn serve(dir: &Path, page: &str, port: u16, open_browser: bool) -> Result<(), String> {
    let server = Server::http(("127.0.0.1", port))
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let address = server.server_addr().to_ip().ok_or("the server has no address")?;
    let address = format!("http://{address}/{page}");
    println!("Serving {address} (Ctrl-C to stop)");
    if open_browser {
        doc::open(&address);
    }
    for request in server.incoming_requests() {
        let reply = match request.method() {
            Method::Get | Method::Head => match doc::resolve(request.url()) {
                Some(relative) => match std::fs::read(dir.join(&relative)) {
                    Ok(contents) => Response::from_data(contents)
                        .with_header(header("Content-Type", content_type(&relative)))
                        // a page with threads needs shared memory, which only a
                        // cross-origin isolated page gets
                        .with_header(header("Cross-Origin-Opener-Policy", "same-origin"))
                        .with_header(header("Cross-Origin-Embedder-Policy", "require-corp"))
                        .with_header(header("Cache-Control", "no-cache")),
                    Err(_) => Response::from_string("not found\n").with_status_code(404),
                },
                None => Response::from_string("not found\n").with_status_code(404),
            },
            _ => Response::from_string("method not allowed\n").with_status_code(405),
        };
        let _ = request.respond(reply);
    }
    Ok(())
}
