//! `ebe doc`: write the documentation of the project's packages to `.ebe/doc`, and serve it.
//!
//! The daemon describes the packages; this process turns the description into pages, into a
//! JSON description, or into Markdown files. A server started with `--serve` asks again
//! whenever a page is loaded, so the browser shows the sources as they are now.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use ebe_daemon::client;
use ebe_daemon::proto::Request;
use ebe_engine::{Code, DocScope, Docs, LintLevel};
use tiny_http::{Header, Method, Response, Server};

type Reply = Response<std::io::Cursor<Vec<u8>>>;

/// What `ebe doc` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Html,
    Json,
    Markdown,
    /// The description itself, with the system it was made on: what `--merge` reads.
    Raw,
}

impl Format {
    fn suffix(self) -> &'static str {
        match self {
            Format::Html => "",
            Format::Json => "-json",
            Format::Markdown => "-md",
            Format::Raw => "-raw",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Html => "html",
            Format::Json => "json",
            Format::Markdown => "markdown",
            Format::Raw => "raw",
        }
    }
}

/// The system descriptions made here are for: `linux-x86_64`.
fn this_target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// What `--format raw` writes to `docs.json`: `{"target": "linux-x86_64", "docs": {..}}`.
fn raw(docs: &Docs, target: &str) -> Result<String, String> {
    let docs = serde_json::to_value(docs).map_err(|e| e.to_string())?;
    serde_json::to_string(&serde_json::json!({ "target": target, "docs": docs }))
        .map_err(|e| e.to_string())
}

/// Where the pages of `scope` go: `.ebe/doc`, `.ebe/doc-core` for the core library,
/// `.ebe/doc-libraries` for core and the dependencies.
pub fn out_dir(root: &Path, scope: DocScope) -> PathBuf {
    format_dir(root, scope, Format::Html)
}

/// Where a format of `scope` goes when no directory is given: `.ebe/doc-md`,
/// `.ebe/doc-core-json`, ...
fn format_dir(root: &Path, scope: DocScope, format: Format) -> PathBuf {
    let name = match scope {
        DocScope::Core => "doc-core",
        DocScope::Libraries => "doc-libraries",
        DocScope::Project | DocScope::WithDependencies | DocScope::All => "doc",
    };
    root.join(".ebe").join(format!("{name}{}", format.suffix()))
}

fn describe(root: &Path, scope: DocScope) -> Result<Docs, String> {
    let response = client::request(root, &Request::Doc { scope })?;
    if let Some(error) = response.error {
        return Err(error);
    }
    response.docs.ok_or_else(|| "the daemon did not describe the project".to_string())
}

/// Bring the pages of `scope` up to date; returns their directory. A link in a doc comment
/// that names nothing is a warning.
pub fn generate(root: &Path, scope: DocScope) -> Result<PathBuf, String> {
    let written = generate_formats(root, scope, &[Format::Html], None)?;
    Ok(written.dirs.into_iter().next().map(|(_, dir)| dir).unwrap_or_else(|| out_dir(root, scope)))
}

/// What `generate_formats` wrote: a directory for each format, and how many links named
/// nothing.
pub struct Written {
    pub dirs: Vec<(Format, PathBuf)>,
    pub warnings: usize,
    /// Those of them that `[lints]` denies, reported as errors.
    pub denied: usize,
}

/// Write each of `formats` of `scope`: to `out`, or below it in a directory named after the
/// format when there are several, or else to `.ebe/doc...`. Each link in a doc comment that
/// names nothing is a warning, told once.
pub fn generate_formats(
    root: &Path,
    scope: DocScope,
    formats: &[Format],
    out: Option<&Path>,
) -> Result<Written, String> {
    let docs = describe(root, scope)?;
    // `[lints]` is for the project's own documentation, not for that of its libraries
    let levels = match scope {
        DocScope::Core | DocScope::Libraries => BTreeMap::new(),
        DocScope::Project | DocScope::WithDependencies | DocScope::All => {
            ebe_engine::read_manifest(root)?.lints
        }
    };
    write_formats(&docs, &this_target(), formats, out, &levels, &|format| {
        format_dir(root, scope, format)
    })
}

/// Merge the descriptions `--format raw` wrote on several systems, and write each of
/// `formats` of the result below `out`.
pub fn merge_formats(raw: &[PathBuf], formats: &[Format], out: &Path) -> Result<Written, String> {
    let mut parts = Vec::new();
    for path in raw {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let not_raw = |e: String| {
            format!("{} is not a description `ebe doc --format raw` wrote: {e}", path.display())
        };
        let mut value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| not_raw(e.to_string()))?;
        let target = value["target"]
            .as_str()
            .ok_or_else(|| not_raw("it names no target".to_string()))?
            .to_string();
        let docs: Docs =
            serde_json::from_value(value["docs"].take()).map_err(|e| not_raw(e.to_string()))?;
        parts.push((target, docs));
    }
    let targets: Vec<&str> = parts.iter().map(|(t, _)| t.as_str()).collect();
    let target = targets.join(", ");
    let docs = ebe_doc::merge(&parts);
    write_formats(&docs, &target, formats, Some(out), &BTreeMap::new(), &|format| {
        out.join(format.name())
    })
}

fn write_formats(
    docs: &Docs,
    target: &str,
    formats: &[Format],
    out: Option<&Path>,
    levels: &BTreeMap<String, LintLevel>,
    default_dir: &dyn Fn(Format) -> PathBuf,
) -> Result<Written, String> {
    let mut warned = BTreeSet::new();
    let mut denied = 0;
    let mut tell = |code: Code, warning: &String| {
        let level = levels.get(code.as_str()).copied().unwrap_or(LintLevel::Warn);
        if level == LintLevel::Allow || !warned.insert(warning.clone()) {
            return;
        }
        let label = if level == LintLevel::Deny { "error" } else { "warning" };
        denied += usize::from(level == LintLevel::Deny);
        eprintln!("{label}[{}]: {warning}", code.as_str());
    };
    for warning in &docs.warnings {
        tell(Code::MissingDocExample, warning);
    }
    let mut dirs = Vec::new();
    for &format in formats {
        let (pages, warnings) = match format {
            Format::Html => ebe_doc::render_with_warnings(docs),
            Format::Json => {
                let options = ebe_doc::JsonOptions {
                    generator: format!("ebe {}", env!("EBE_VERSION")),
                    target: target.to_string(),
                };
                ebe_doc::render_json(docs, &options)
            }
            Format::Markdown => ebe_doc::render_markdown(docs),
            Format::Raw => (
                vec![ebe_doc::Page { path: "docs.json".to_string(), contents: raw(docs, target)? }],
                Vec::new(),
            ),
        };
        for warning in &warnings {
            tell(Code::BrokenDocLink, warning);
        }
        let dir = match out {
            Some(out) if formats.len() == 1 => out.to_path_buf(),
            Some(out) => out.join(format.name()),
            None => default_dir(format),
        };
        ebe_doc::write(&pages, &dir)?;
        dirs.push((format, dir));
    }
    Ok(Written { dirs, warnings: warned.len(), denied })
}

/// The Markdown of one documented thing, looked for in the project, its dependencies and the
/// core library.
pub fn show(root: &Path, name: &str) -> Result<String, String> {
    let docs = describe(root, DocScope::All)?;
    ebe_doc::show(&docs, name)
}

/// Show a page or an address in the user's browser. Not being able to is no reason to fail:
/// the documentation is there either way.
pub fn open(target: &str) {
    let (program, prefix): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        // `start` is built into the shell; its first quoted argument is a window title.
        ("cmd", &["/C", "start", ""])
    } else {
        ("xdg-open", &[])
    };
    let started = std::process::Command::new(program)
        .args(prefix)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(e) = started {
        eprintln!("warning: cannot open the browser with `{program}`: {e}");
    }
}

/// Serve the documentation to this machine until the process is stopped.
pub fn serve(root: &Path, port: u16, open_browser: bool, scope: DocScope) -> Result<(), String> {
    let out = generate(root, scope)?;
    let server = Server::http(("127.0.0.1", port))
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let address = server.server_addr().to_ip().ok_or("the server has no address")?;
    let address = format!("http://{address}/");
    println!("Serving documentation at {address} (Ctrl-C to stop)");
    if open_browser {
        open(&address);
    }
    for request in server.incoming_requests() {
        let reply = match request.method() {
            Method::Get | Method::Head => page(root, &out, request.url(), scope),
            _ => text(405, "method not allowed"),
        };
        // a browser that went away is not a problem of the server's
        let _ = request.respond(reply);
    }
    Ok(())
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes())
        .expect("header names and values are plain text")
}

fn text(status: u16, message: &str) -> Reply {
    Response::from_string(format!("{message}\n"))
        .with_status_code(status)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"))
}

/// What a file of the site is, by its name.
fn content_type(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()? {
        "html" => Some("text/html; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "js" => Some("text/javascript; charset=utf-8"),
        _ => None,
    }
}

/// The file an address names, below the directory of the site. An address that tries to
/// leave that directory names nothing.
pub(crate) fn resolve(address: &str) -> Option<PathBuf> {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let path = percent_decode(path)?;
    let mut file = PathBuf::new();
    for part in path.split('/') {
        match part {
            "" => {}
            "." | ".." => return None,
            // A colon could name a drive on Windows, which `push` would put in place of
            // the directory of the site.
            part if part.contains(['\0', '\\', ':']) => return None,
            part => file.push(part),
        }
    }
    if path.ends_with('/') || file.as_os_str().is_empty() {
        file.push("index.html");
    }
    Some(file)
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let digits = bytes.get(i + 1..i + 3)?;
            let value = |digit: u8| (digit as char).to_digit(16);
            out.push((value(digits[0])? * 16 + value(digits[1])?) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn page(root: &Path, out: &Path, address: &str, scope: DocScope) -> Reply {
    let Some(relative) = resolve(address) else { return text(404, "not found") };
    let file = out.join(&relative);
    if file.is_dir() {
        // the links of a package's page are relative to its directory
        let path = address.split(['?', '#']).next().unwrap_or_default();
        return text(301, "moved").with_header(header("Location", &format!("{path}/")));
    }
    let Some(kind) = content_type(&file) else { return text(404, "not found") };
    if kind.starts_with("text/html")
        && let Err(e) = generate(root, scope)
    {
        // the pages written last are still better than none
        eprintln!("error: {e}");
    }
    match std::fs::read(&file) {
        Ok(contents) => Response::from_data(contents)
            .with_header(header("Content-Type", kind))
            .with_header(header("Cache-Control", "no-cache")),
        Err(_) => text(404, "not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_name_files_of_the_site_only() {
        let file = |address: &str| resolve(address).map(|p| p.to_string_lossy().replace('\\', "/"));
        assert_eq!(file("/").as_deref(), Some("index.html"));
        assert_eq!(file("").as_deref(), Some("index.html"));
        assert_eq!(file("/style.css?v=1").as_deref(), Some("style.css"));
        assert_eq!(file("/shapes/").as_deref(), Some("shapes/index.html"));
        assert_eq!(
            file("/shapes/struct.Circle.html#method.area").as_deref(),
            Some("shapes/struct.Circle.html")
        );
        assert_eq!(file("/a%20b/enum.%C5%81.html").as_deref(), Some("a b/enum.Ł.html"));
        assert_eq!(file("//shapes//index.html").as_deref(), Some("shapes/index.html"));

        assert_eq!(file("/../ebe.toml"), None);
        assert_eq!(file("/shapes/../../ebe.toml"), None);
        assert_eq!(file("/%2e%2e/ebe.toml"), None);
        assert_eq!(file("/..%2Febe.toml"), None);
        assert_eq!(file("/a%5C..%5Cb"), None);
        assert_eq!(file("/a%00.html"), None);
        assert_eq!(file("/C:/Windows/win.ini"), None);
        assert_eq!(file("/C%3A%5Cx.html"), None);
        assert_eq!(file("/a/D:x.html"), None);
        assert_eq!(file("/bad%zz"), None);
        assert_eq!(file("/cut%4"), None);
        assert_eq!(file("/%ff"), None);
    }

    #[test]
    fn only_pages_styles_and_scripts_are_served() {
        assert_eq!(content_type(Path::new("index.html")), Some("text/html; charset=utf-8"));
        assert_eq!(content_type(Path::new("style.css")), Some("text/css; charset=utf-8"));
        assert_eq!(content_type(Path::new("search.js")), Some("text/javascript; charset=utf-8"));
        assert_eq!(content_type(Path::new("cache.redb")), None);
        assert_eq!(content_type(Path::new("html")), None);
    }
}
