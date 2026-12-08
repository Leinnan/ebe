//! Embedded offline static assets for the `ebe inspect --serve` web UI.

pub const INDEX_HTML: &str = include_str!("assets/index.html");
pub const STYLE_CSS: &str = include_str!("assets/style.css");
pub const APP_JS: &str = include_str!("assets/app.js");

/// Look up an embedded static asset by HTTP request path.
pub fn asset(path: &str) -> Option<(&'static str, &'static str)> {
    match path {
        "/" | "/index.html" => Some(("text/html; charset=utf-8", INDEX_HTML)),
        "/style.css" => Some(("text/css; charset=utf-8", STYLE_CSS)),
        "/app.js" => Some(("application/javascript; charset=utf-8", APP_JS)),
        _ => None,
    }
}
