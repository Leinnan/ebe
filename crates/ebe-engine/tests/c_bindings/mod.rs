//! Turns the description of a C library's API (`native/api/*.json`, which `dump.rs` makes
//! from the headers) into the Ebe declarations of its package: `src/sys/ffi.ebe` (the
//! functions and the structs, under their C names), `src/enums.ebe` (the enumeration and
//! macro constants, without the library's prefix) and, for a library whose headers define
//! functions inline, a C file that gives each of them a symbol.
//!
//! A library with two sets of headers (WebGPU: wgpu-native's on the desktop, Dawn's in the
//! browser) has a description of each; `merge` makes one of them, in which what only one has
//! or what differs says so, and becomes a declaration under `#[cfg]`.
//!
//! `tests/sdl3.rs`, `tests/box3d.rs` and `tests/wgpu.rs` check that the files in the
//! repository are what this produces, and rewrite them when `UPDATE_EXPECT` is set.

// each library's test uses a part of this
#![allow(dead_code)]

pub mod dump;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use serde_json::Value;

/// Words Ebe reserves, which a C name may not use as it is.
const KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "mut",
    "struct",
    "enum",
    "impl",
    "const",
    "static",
    "async",
    "await",
    "use",
    "pub",
    "extern",
    "unchecked",
    "if",
    "else",
    "match",
    "while",
    "loop",
    "for",
    "in",
    "return",
    "break",
    "continue",
    "defer",
    "as",
    "true",
    "false",
    "trait",
    "dyn",
    "where",
    "self",
    "Self",
    "str",
    "type",
    "mod",
    "move",
    "ref",
    "box",
];

/// How one library becomes a package.
#[derive(Default)]
pub struct Config<'a> {
    /// The package, as programs name it.
    pub package: &'a str,
    /// What the library is, for the files' header comment.
    pub title: &'a str,
    /// How C constant names become Ebe ones: the first prefix that matches is replaced.
    pub renames: &'a [(&'a str, &'a str)],
    /// Constants whose C type is wider than what they are used as, by prefix.
    pub constant_types: &'a [(&'a str, &'a str)],
    /// Functions that are not the library's, with the reason.
    pub not_bound: &'a [(&'a str, &'a str)],
    /// The package whose `sys` declares the types this library's functions take, and its
    /// API description: SDL itself, for SDL_image, SDL_ttf and SDL_mixer.
    pub foreign: Option<(&'a str, &'a str)>,
    /// The test that checks and regenerates the files, for their header comment.
    pub test: &'a str,
    /// Constant names in capitals with underscores between words, whatever C calls them
    /// (`b3_staticBody` becomes `STATIC_BODY`).
    pub screaming: bool,
    /// Bind the functions the headers define inline through a C file that gives each a
    /// symbol of its own.
    pub inline: Option<Inline<'a>>,
    /// The second description the one given was merged with, for the files' header comment
    /// (`wgpu_web`); empty when there is one.
    pub also: &'a str,
    /// Each C enumeration as an Ebe `enum` (`WGPUAddressMode_Repeat` is
    /// `AddressMode::Repeat`) instead of a constant for each of its values. The functions
    /// and structs take its number all the same: `mode as i32`.
    pub typed_enums: bool,
    /// C enum names exposed on both targets as Ebe types, with package-level documentation.
    /// This leaves the native-only C declarations gated.
    pub portable_enums: &'a [(&'a str, &'a str)],
    /// Give every struct an `init()`: its members as the library's initializer macro sets
    /// them where the description has one, and zero otherwise.
    pub init: bool,
}

/// The C file that makes a header's inline functions callable from Ebe.
pub struct Inline<'a> {
    /// What each function's symbol is called: the prefix, then its C name.
    pub prefix: &'a str,
    /// The headers it includes, as `#include <..>` names.
    pub includes: &'a [&'a str],
}

pub struct Bindings {
    pub ffi: String,
    pub enums: String,
    /// Every struct with a layout, for the test that compares it with C's.
    pub structs: Vec<StructInfo>,
    /// The C functions declared, by C name.
    pub functions: BTreeSet<String>,
    /// The C functions left out, with the reason.
    pub skipped: Vec<(String, String)>,
    /// The C file that gives the header's inline functions symbols, when the config asks.
    pub inline: Option<String>,
}

pub struct StructInfo {
    pub name: String,
    /// `desktop` or `web` for a struct only one of two merged descriptions has.
    pub only: Option<String>,
    /// (Ebe field name, its Ebe type with `sys::` before the package's own type names, C member).
    pub fields: Vec<(String, String, String)>,
}

/// A C type, as written in the headers.
#[derive(Clone, Debug)]
enum CTy {
    Named(String),
    Ptr(Box<CTy>),
    Array(Box<CTy>, usize),
    /// A pointer to a function.
    Fn(Box<CTy>, Vec<CTy>),
    /// A function type, which a typedef can name and a pointer point to.
    FnType(Box<CTy>, Vec<CTy>),
}

/// An Ebe type.
#[derive(Clone, Debug)]
enum Ty {
    Void,
    /// An Ebe number type or `bool`.
    Prim(&'static str),
    /// Something only ever behind a pointer, which Ebe sees as bytes.
    Bytes,
    /// A struct C never shows the insides of: a typed handle. The package that declares it.
    Handle(String, Option<String>),
    /// A struct or union laid out in Ebe, and the package that declares it.
    Struct(String, Option<String>),
    Ptr(Box<Ty>),
    Array(Box<Ty>, usize),
    Fn(Vec<Ty>, Box<Ty>),
}

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("{name}_") } else { name.to_string() }
}

/// Split at the commas that are not inside parentheses.
fn split_params(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        out.push(last);
    }
    out
}

fn parse(text: &str) -> CTy {
    let text = text.trim();
    if let Some(at) = text.find("(*)") {
        let ret = parse(&text[..at]);
        let rest = text[at + 3..].trim();
        let inner = rest
            .strip_prefix('(')
            .and_then(|r| r.strip_suffix(')'))
            .unwrap_or_else(|| panic!("{text}"));
        let params = if inner.trim() == "void" {
            Vec::new()
        } else {
            split_params(inner).into_iter().map(parse).collect()
        };
        return CTy::Fn(Box::new(ret), params);
    }
    // a function type (not a pointer to one), which a typedef names: `float (int, void *)`
    if text.ends_with(')')
        && let Some(open) = text.find('(')
    {
        let ret = parse(&text[..open]);
        let inner = &text[open + 1..text.len() - 1];
        let params = if inner.trim() == "void" {
            Vec::new()
        } else {
            split_params(inner).into_iter().map(parse).collect()
        };
        return CTy::FnType(Box::new(ret), params);
    }
    if let Some(open) = text.strip_suffix(']').and_then(|t| t.rfind('[')) {
        let len =
            text[open + 1..text.len() - 1].trim().parse().unwrap_or_else(|_| panic!("{text}"));
        return CTy::Array(Box::new(parse(&text[..open])), len);
    }
    let text = text.strip_suffix("const").map(str::trim_end).unwrap_or(text);
    if let Some(inner) = text.strip_suffix('*') {
        return CTy::Ptr(Box::new(parse(inner)));
    }
    let mut base = text;
    for word in ["const ", "volatile ", "struct ", "union ", "enum "] {
        while let Some(rest) = base.strip_prefix(word) {
            base = rest.trim_start();
        }
    }
    CTy::Named(base.trim().to_string())
}

/// What C's own types and the fixed-width typedefs are in Ebe. `None`: not bindable.
fn builtin(name: &str) -> Option<Option<Ty>> {
    let prim = |p| Some(Some(Ty::Prim(p)));
    match name {
        "void" => Some(Some(Ty::Void)),
        "bool" | "_Bool" => prim("bool"),
        "char" | "unsigned char" | "uint8_t" | "Uint8" => prim("u8"),
        "signed char" | "int8_t" | "Sint8" => prim("i8"),
        "short" | "int16_t" | "Sint16" => prim("i16"),
        "unsigned short" | "uint16_t" | "Uint16" => prim("u16"),
        "int" | "int32_t" | "Sint32" => prim("i32"),
        "unsigned int" | "uint32_t" | "Uint32" => prim("u32"),
        "long long" | "int64_t" | "Sint64" => prim("i64"),
        "unsigned long long" | "uint64_t" | "Uint64" => prim("u64"),
        "float" => prim("f32"),
        "double" => prim("f64"),
        "size_t" | "uintptr_t" => prim("usize"),
        "intptr_t" => prim("isize"),
        // only behind pointers: their size is the system's or they are another library's
        "wchar_t"
        | "XEvent"
        | "VkAllocationCallbacks"
        | "SDL_iconv_data_t"
        | "SDL_GLContextState" => Some(Some(Ty::Bytes)),
        // Vulkan's handles: dispatchable ones are pointers, the others 64-bit numbers
        "VkInstance" | "VkPhysicalDevice" => Some(Some(Ty::Ptr(Box::new(Ty::Bytes)))),
        "VkSurfaceKHR" => prim("u64"),
        "long" | "unsigned long" | "va_list" | "__builtin_va_list" | "__va_list_tag" => Some(None),
        _ => None,
    }
}

/// The declarations of one API description, by name.
struct Decls<'a> {
    typedefs: BTreeMap<&'a str, &'a Value>,
    records: BTreeMap<&'a str, &'a Value>,
    enums: BTreeMap<&'a str, &'a Value>,
}

impl<'a> Decls<'a> {
    fn of(api: &'a Value) -> Decls<'a> {
        let by_name = |key: &str| -> BTreeMap<&'a str, &'a Value> {
            api[key]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["name"] != "")
                .map(|v| (v["name"].as_str().unwrap(), v))
                .collect()
        };
        Decls {
            typedefs: by_name("typedefs"),
            records: by_name("records"),
            enums: by_name("enums"),
        }
    }
}

struct Cx<'a> {
    own: Decls<'a>,
    foreign: Option<(&'a str, Decls<'a>)>,
}

/// The integer type of a C enumeration: `i32`, unless a value needs `u32`.
fn enum_type(e: &Value) -> &'static str {
    if let Some(underlying) = e["underlying"].as_str()
        && let Some(Some(Ty::Prim(p))) = builtin(underlying)
    {
        return p;
    }
    let big = e["constants"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["value"].as_str().unwrap().parse::<i64>().unwrap() > i32::MAX as i64);
    if big { "u32" } else { "i32" }
}

impl<'a> Cx<'a> {
    /// The Ebe type of a C type, or why it has none.
    fn ty(&self, c: &CTy) -> Result<Ty, String> {
        match c {
            CTy::Named(name) => self.named(name),
            // a pointer to a function type is the function pointer
            CTy::Ptr(inner) if self.is_fn_type(inner) => self.ty(inner),
            CTy::Ptr(inner) => Ok(Ty::Ptr(Box::new(self.ty(inner)?))),
            CTy::Array(inner, len) => Ok(Ty::Array(Box::new(self.ty(inner)?), *len)),
            CTy::Fn(ret, params) | CTy::FnType(ret, params) => {
                let ret = self.ty(ret)?;
                let params = params.iter().map(|p| self.ty(p)).collect::<Result<Vec<_>, _>>()?;
                // structs cross by value both ways; an array is no value in C
                if params.iter().chain([&ret]).any(|t| matches!(t, Ty::Array(..))) {
                    return Err("a callback that passes an array".to_string());
                }
                Ok(Ty::Fn(params, Box::new(ret)))
            }
        }
    }

    /// Whether a C type is a function type (not a pointer to one), through typedefs.
    fn is_fn_type(&self, c: &CTy) -> bool {
        match c {
            CTy::FnType(..) => true,
            CTy::Named(name) => {
                let decls = std::iter::once(&self.own).chain(self.foreign.as_ref().map(|(_, d)| d));
                decls.filter_map(|d| d.typedefs.get(name.as_str())).any(|t| {
                    let ty = t["type"].as_str().unwrap();
                    ty != "enum" && self.is_fn_type(&parse(ty))
                })
            }
            _ => false,
        }
    }

    fn named(&self, name: &str) -> Result<Ty, String> {
        match builtin(name) {
            Some(Some(ty)) => return Ok(ty),
            Some(None) => return Err(format!("a C `{name}`")),
            None => {}
        }
        if let Some(ty) = self.in_decls(&self.own, name, None)? {
            return Ok(ty);
        }
        if let Some((package, decls)) = &self.foreign
            && let Some(ty) = self.in_decls(decls, name, Some(package))?
        {
            return Ok(ty);
        }
        panic!("unknown C type `{name}`")
    }

    fn in_decls(
        &self,
        decls: &Decls,
        name: &str,
        package: Option<&str>,
    ) -> Result<Option<Ty>, String> {
        if let Some(t) = decls.typedefs.get(name) {
            let ty = t["type"].as_str().unwrap();
            if ty == "enum" {
                return Ok(Some(Ty::Prim("i32")));
            }
            return self.ty(&parse(ty)).map(Some);
        }
        if let Some(e) = decls.enums.get(name) {
            return Ok(Some(Ty::Prim(enum_type(e))));
        }
        if let Some(r) = decls.records.get(name) {
            let package = package.map(str::to_string);
            return Ok(Some(if r["opaque"] == true {
                Ty::Handle(name.to_string(), package)
            } else {
                Ty::Struct(name.to_string(), package)
            }));
        }
        Ok(None)
    }

    fn record(&self, name: &str) -> &'a Value {
        self.own
            .records
            .get(name)
            .copied()
            .or_else(|| self.foreign.as_ref().and_then(|(_, d)| d.records.get(name).copied()))
            .unwrap()
    }

    /// Size and alignment, with pointers of `ptr` bytes.
    fn size_align(&self, ty: &Ty, ptr: usize) -> (usize, usize) {
        match ty {
            Ty::Prim(p) => match *p {
                "bool" | "u8" | "i8" => (1, 1),
                "u16" | "i16" => (2, 2),
                "u32" | "i32" | "f32" => (4, 4),
                "u64" | "i64" | "f64" => (8, 8),
                "usize" | "isize" => (ptr, ptr),
                _ => unreachable!(),
            },
            Ty::Ptr(_) | Ty::Fn(..) => (ptr, ptr),
            Ty::Array(inner, n) => {
                let (s, a) = self.size_align(inner, ptr);
                (s * n, a)
            }
            Ty::Struct(name, _) => self.record_layout(self.record(name), ptr),
            Ty::Void | Ty::Bytes | Ty::Handle(..) => panic!("{ty:?} has no size"),
        }
    }

    fn record_layout(&self, r: &Value, ptr: usize) -> (usize, usize) {
        let union = r["kind"] == "union";
        // in bits, for bitfields, which share a unit of their type while they fit in it
        let (mut bits, mut align) = (0, 1);
        for f in r["fields"].as_array().unwrap() {
            let (s, a) = self.field_layout(f, ptr);
            align = align.max(a);
            let width = match f["bits"].as_u64() {
                Some(width) => {
                    let unit = s * 8;
                    if !union && bits % unit + width as usize > unit {
                        bits = round_up(bits, unit);
                    }
                    width as usize
                }
                None => {
                    if !union {
                        bits = round_up(bits, a * 8);
                    }
                    s * 8
                }
            };
            bits = if union { bits.max(width) } else { bits + width };
        }
        (round_up(bits.div_ceil(8), align), align)
    }

    fn field_layout(&self, f: &Value, ptr: usize) -> (usize, usize) {
        match f.get("record") {
            Some(r) => self.record_layout(r, ptr),
            None => match self.ty(&parse(f["type"].as_str().unwrap())) {
                Ok(ty) => self.size_align(&ty, ptr),
                Err(_) => (ptr, ptr),
            },
        }
    }
}

impl<'a> Cx<'a> {
    /// The Ebe expression of a `ty` as the library initializes it: what the struct's
    /// initializer macro gives the member at the C path `path`, or zero.
    fn initial(&self, ty: &Ty, path: &str, values: &Value, ptr: usize) -> String {
        let given = values[path].as_str();
        match ty {
            Ty::Prim("bool") => given.is_some_and(|v| v != "0").to_string(),
            Ty::Prim(p @ ("f32" | "f64")) => match given {
                None | Some("0") => "0.0".to_string(),
                Some("nan") => format!("{p}::NAN"),
                Some(v) if v.contains(['.', 'e']) => v.to_string(),
                Some(v) => format!("{v}.0"),
            },
            Ty::Prim(p) => {
                let v = given.unwrap_or("0");
                // the description is made where a `size_t` has 64 bits
                let max = match *p {
                    "u32" => Some(u32::MAX as u64),
                    "u64" | "usize" => Some(u64::MAX),
                    _ => None,
                };
                if max.is_some_and(|m| v == m.to_string()) {
                    format!("{p}::MAX")
                } else {
                    v.to_string()
                }
            }
            Ty::Ptr(inner) => {
                assert!(given.is_none_or(|v| v == "0"), "{path} starts as a pointer to something");
                match &**inner {
                    Ty::Void => "null::<u8>()".to_string(),
                    inner => format!("null::<{}>()", inner.render("")),
                }
            }
            Ty::Fn(..) => {
                assert!(given.is_none_or(|v| v == "0"), "{path} starts as a function");
                format!("unchecked {{ null::<u8>() as {} }}", ty.render(""))
            }
            Ty::Array(inner, n) => {
                format!("[{}; {n}]", self.initial(inner, path, &Value::Null, ptr))
            }
            Ty::Struct(name, _) => {
                let members: Vec<String> = self
                    .members(self.record(name), &format!("{path}."), values, ptr)
                    .iter()
                    .map(|(f, e)| format!("{f}: {e}"))
                    .collect();
                format!("{} {{ {} }}", ty.render(""), members.join(", "))
            }
            Ty::Void | Ty::Bytes | Ty::Handle(..) => panic!("{path}: {ty:?} has no value"),
        }
    }

    /// The fields of a struct as Ebe declares it, each with its `initial` value. The C
    /// paths of its members start with `prefix`.
    fn members(
        &self,
        r: &Value,
        prefix: &str,
        values: &Value,
        ptr: usize,
    ) -> Vec<(String, String)> {
        if r["kind"] == "union" {
            let (size, align) = self.record_layout(r, ptr);
            return vec![("data".to_string(), format!("[0; {}]", size / align))];
        }
        let fields = r["fields"].as_array().unwrap();
        let anonymous = fields.iter().filter(|f| f["name"].is_null()).count();
        let mut unnamed = 0;
        let mut out = Vec::new();
        for f in fields {
            let fname = match f["name"].as_str() {
                Some(cname) => ident(cname),
                None => {
                    unnamed += 1;
                    if anonymous == 1 { "u".to_string() } else { format!("u{}", unnamed - 1) }
                }
            };
            let value = match f.get("record") {
                Some(nested) => {
                    let (size, align) = self.record_layout(nested, ptr);
                    format!("[0; {}]", size / align)
                }
                None => match self.ty(&parse(f["type"].as_str().unwrap())) {
                    Ok(ty) => self.initial(
                        &ty,
                        &format!("{prefix}{}", f["name"].as_str().unwrap()),
                        values,
                        ptr,
                    ),
                    Err(_) => "null::<u8>()".to_string(),
                },
            };
            out.push((fname, value));
        }
        out
    }
}

fn round_up(n: usize, a: usize) -> usize {
    n.div_ceil(a) * a
}

/// `#[cfg]` for what only one of two merged descriptions has: the desktop's or the
/// browser's.
fn cfg(item: &Value) -> &'static str {
    cfg_of(item["only"].as_str())
}

fn cfg_of(only: Option<&str>) -> &'static str {
    match only {
        Some("desktop") => "#[cfg(not(arch = \"wasm32\"))]\n",
        Some("web") => "#[cfg(arch = \"wasm32\")]\n",
        Some(other) => panic!("only {other}"),
        None => "",
    }
}

/// The description without what does not change a declaration: the documentation, and the
/// header a function is in.
fn bare(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| *k != "doc" && *k != "header")
                .map(|(k, v)| (k.clone(), bare(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(bare).collect()),
        other => other.clone(),
    }
}

/// One description from a library's two: the desktop's headers and the browser's. What both
/// have alike is there once; what one has is marked `"only": "desktop"` or `"only": "web"`,
/// and what differs is there twice, once for each. An enumeration has the constants of
/// both, marked the same way. Returns the description and the names of what differs, which
/// the library's test keeps a list of.
pub fn merge(desktop: &str, web: &str) -> (String, Vec<String>) {
    let desktop: Value = serde_json::from_str(desktop).unwrap();
    let web: Value = serde_json::from_str(web).unwrap();
    let only = |item: &Value, side: &str| {
        let mut item = item.clone();
        item["only"] = Value::String(side.to_string());
        item
    };
    let mut differing = Vec::new();
    let mut out = serde_json::Map::new();
    for key in ["typedefs", "records", "enums", "functions", "constants", "variables"] {
        let empty = Vec::new();
        let ours = desktop[key].as_array().unwrap_or(&empty);
        let theirs = web[key].as_array().unwrap_or(&empty);
        let name = |v: &Value| {
            v["name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| panic!("a nameless one of the {key}"))
                .to_string()
        };
        let by_name: BTreeMap<String, &Value> = theirs.iter().map(|v| (name(v), v)).collect();
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        for d in ours {
            let n = name(d);
            seen.insert(n.clone());
            match by_name.get(&n) {
                None => items.push(only(d, "desktop")),
                Some(w) if bare(d) == bare(w) => items.push(d.clone()),
                Some(w) if key == "enums" => {
                    assert_eq!(d["underlying"], w["underlying"], "{n}");
                    let theirs: BTreeMap<&str, &Value> = w["constants"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|c| (c["name"].as_str().unwrap(), c))
                        .collect();
                    let mut constants = Vec::new();
                    let mut seen = BTreeSet::new();
                    for c in d["constants"].as_array().unwrap() {
                        let cn = c["name"].as_str().unwrap();
                        seen.insert(cn);
                        match theirs.get(cn) {
                            None => constants.push(only(c, "desktop")),
                            Some(t) if t["value"] == c["value"] => constants.push(c.clone()),
                            Some(t) => {
                                differing.push(cn.to_string());
                                constants.push(only(c, "desktop"));
                                constants.push(only(t, "web"));
                            }
                        }
                    }
                    constants.extend(
                        w["constants"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|c| !seen.contains(c["name"].as_str().unwrap()))
                            .map(|c| only(c, "web")),
                    );
                    let mut e = d.clone();
                    e["constants"] = Value::Array(constants);
                    items.push(e);
                }
                Some(w) => {
                    differing.push(n);
                    items.push(only(d, "desktop"));
                    items.push(only(w, "web"));
                }
            }
        }
        items.extend(theirs.iter().filter(|w| !seen.contains(&name(w))).map(|w| only(w, "web")));
        out.insert(key.to_string(), Value::Array(items));
    }
    (serde_json::to_string(&Value::Object(out)).unwrap(), differing)
}

impl Ty {
    /// The type in Ebe; the package's own type names get `local` before them, another
    /// package's its `sys::` path.
    fn render(&self, local: &str) -> String {
        match self {
            Ty::Void => "()".to_string(),
            Ty::Prim(p) => p.to_string(),
            Ty::Bytes => "u8".to_string(),
            Ty::Handle(name, package) | Ty::Struct(name, package) => match package {
                Some(p) => format!("{p}::sys::{name}"),
                None => format!("{local}{name}"),
            },
            Ty::Ptr(inner) => match &**inner {
                Ty::Void => "*u8".to_string(),
                inner => format!("*{}", inner.render(local)),
            },
            Ty::Array(inner, n) => format!("[{}; {n}]", inner.render(local)),
            Ty::Fn(params, ret) => {
                let params: Vec<String> = params.iter().map(|p| p.render(local)).collect();
                match &**ret {
                    Ty::Void => format!("fn({})", params.join(", ")),
                    ret => format!("fn({}) -> {}", params.join(", "), ret.render(local)),
                }
            }
        }
    }
}

/// An integer of `align` bytes, for the bytes of a union.
fn unit(align: usize) -> &'static str {
    match align {
        1 => "u8",
        2 => "u16",
        4 => "u32",
        8 => "u64",
        _ => panic!("alignment {align}"),
    }
}

fn doc(out: &mut String, indent: &str, item: &Value) {
    if let Some(d) = item["doc"].as_str() {
        let _ = writeln!(out, "{indent}/// {d}");
    }
}

/// A C name without the library's prefix.
fn renamed(config: &Config, name: &str) -> String {
    for (from, to) in config.renames {
        if let Some(rest) = name.strip_prefix(from) {
            return format!("{to}{rest}");
        }
    }
    panic!("no rename for {name}")
}

/// The Ebe name of a C constant.
fn constant_name(config: &Config, name: &str) -> String {
    let name = renamed(config, name);
    if config.screaming { screaming(&name) } else { name }
}

/// The Ebe name of a constant of the C enumeration `of`, which starts with its name:
/// `WGPUFilterMode_Linear` is `Linear`. A name cannot start with a digit, so `2DArray` is
/// `D2Array`. An enumeration that adds values to another names them after that one
/// (`WGPUSType_DeviceExtras` in `WGPUNativeSType`): what follows the `_` is the name.
fn variant_name(of: &str, constant: &str) -> String {
    let name = match constant.strip_prefix(of).and_then(|n| n.strip_prefix('_')) {
        Some(name) => name,
        None => {
            constant
                .split_once('_')
                .unwrap_or_else(|| panic!("{constant} is not named after {of}"))
                .1
        }
    };
    let digits = name.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return name.to_string();
    }
    let rest = name[digits..]
        .strip_prefix('D')
        .unwrap_or_else(|| panic!("{constant} starts with a number"));
    format!("D{}{rest}", &name[..digits])
}

/// `staticBody` as `STATIC_BODY`, `AABB_Overlap` as `AABB_OVERLAP`, `MAX_WORKERS` as it is.
fn screaming(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1);
        // a word starts at a capital after a small letter or digit, or at the last capital of
        // a run that a small letter follows (`AABBCast` is `AABB_CAST`)
        let starts = c.is_ascii_uppercase()
            && prev.is_some_and(|p| {
                p.is_ascii_lowercase()
                    || p.is_ascii_digit()
                    || (p.is_ascii_uppercase() && next.is_some_and(|n| n.is_ascii_lowercase()))
            });
        if starts && !out.ends_with('_') {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn header(config: &Config) -> String {
    if !config.also.is_empty() {
        return format!(
            "// Generated by crates/ebe-engine/tests/c_bindings from native/api/{}_api.json and\n\
             // native/api/{}_api.json, the descriptions of the headers of\n\
             // {}: do not edit. To regenerate, run\n\
             // `UPDATE_EXPECT=1 cargo test -p ebe-engine --test {}`.\n",
            config.package, config.also, config.title, config.test
        );
    }
    format!(
        "// Generated by crates/ebe-engine/tests/c_bindings from native/api/{}_api.json, the\n\
         // description of {}'s headers: do not edit. To regenerate, run\n\
         // `UPDATE_EXPECT=1 cargo test -p ebe-engine --test {}`.\n",
        config.package, config.title, config.test
    )
}

/// A C parameter declaration: `type name`, with the name inside a function pointer's
/// parentheses.
fn c_param(ty: &str, name: &str) -> String {
    match ty.find("(*)") {
        Some(at) => format!("{}(*{name}){}", &ty[..at], &ty[at + 3..]),
        None if ty.ends_with('*') => format!("{ty}{name}"),
        None => format!("{ty} {name}"),
    }
}

pub fn generate(json: &str, config: &Config) -> Bindings {
    let api: Value = serde_json::from_str(json).unwrap();
    let foreign_api: Option<(&str, Value)> =
        config.foreign.map(|(p, j)| (p, serde_json::from_str(j).unwrap()));
    let cx =
        Cx { own: Decls::of(&api), foreign: foreign_api.as_ref().map(|(p, v)| (*p, Decls::of(v))) };

    let mut ffi = header(config);
    ffi.push_str("//\n// The C API under its C names. Structs are laid out as in C; a union is its bytes, read\n// through a pointer to the member's struct; a struct C never shows is a handle, used through\n// pointers only.\n\n");
    if let Some((package, _)) = config.foreign {
        let _ = writeln!(ffi, "use {package};\n");
    }
    let mut structs = Vec::new();

    // handles
    for r in api["records"].as_array().unwrap().iter().filter(|r| r["opaque"] == true) {
        doc(&mut ffi, "", r);
        let _ = writeln!(
            ffi,
            "{}pub struct {} {{\n    _private: u8,\n}}\n",
            cfg(r),
            r["name"].as_str().unwrap()
        );
    }

    // structs and unions
    for r in api["records"].as_array().unwrap().iter().filter(|r| r["opaque"] != true) {
        let name = r["name"].as_str().unwrap();
        let mut info = StructInfo {
            name: name.to_string(),
            only: r["only"].as_str().map(str::to_string),
            fields: Vec::new(),
        };
        // what the struct is for pointers of 8 bytes and of 4, as declarations: one when
        // they are alike or when only the desktop or the browser has the struct
        fn variants<'t, T: PartialEq>(
            r: &Value,
            wide: &'t T,
            narrow: &'t T,
        ) -> Vec<(&'static str, &'t T)> {
            match r["only"].as_str() {
                Some("desktop") => vec![(cfg(r), wide)],
                Some(_) => vec![(cfg(r), narrow)],
                None if wide == narrow => vec![("", wide)],
                None => vec![
                    ("#[cfg(arch = \"aarch64\")]\n", wide),
                    ("#[cfg(arch = \"x86_64\")]\n", wide),
                    ("#[cfg(arch = \"wasm32\")]\n", narrow),
                ],
            }
        }
        if r["kind"] == "union" {
            let members: Vec<String> = r["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| format!("`{}`", f["name"].as_str().unwrap()))
                .collect();
            let wide = cx.record_layout(r, 8);
            let narrow = cx.record_layout(r, 4);
            // a union with pointers in it is smaller in the browser, where they have 32 bits
            let variants: Vec<(&str, (usize, usize))> =
                variants(r, &wide, &narrow).into_iter().map(|(cfg, v)| (cfg, *v)).collect();
            for (i, (cfg, (size, align))) in variants.iter().enumerate() {
                if i == 0 {
                    doc(&mut ffi, "", r);
                }
                let _ = writeln!(ffi, "{cfg}#[copy]\npub struct {name} {{");
                let _ = writeln!(
                    ffi,
                    "    /// The union's bytes; its members are {}.",
                    members.join(", ")
                );
                let _ = writeln!(ffi, "    pub data: [{}; {}],", unit(*align), size / align);
                if i + 1 < variants.len() {
                    let _ = writeln!(ffi, "}}\n");
                }
            }
        } else {
            // the body for pointers of `ptr` bytes: only the bytes of an anonymous union
            // depend on it, a pointer field is a pointer in Ebe too
            let anonymous =
                r["fields"].as_array().unwrap().iter().filter(|f| f["name"].is_null()).count();
            let body = |ptr: usize, info: &mut StructInfo| {
                let mut out = String::new();
                let mut unnamed = 0;
                for f in r["fields"].as_array().unwrap() {
                    let (cname, fname) = match f["name"].as_str() {
                        Some(cname) => (cname.to_string(), ident(cname)),
                        // an anonymous union: its members are the struct's, at its offset
                        None => {
                            let first =
                                f["record"]["fields"][0]["name"].as_str().unwrap().to_string();
                            let fname = if anonymous == 1 {
                                "u".to_string()
                            } else {
                                format!("u{unnamed}")
                            };
                            unnamed += 1;
                            (first, fname)
                        }
                    };
                    assert!(f["bitfield"] != true, "{name}.{cname} is a bitfield");
                    let (rendered, local) = match f.get("record") {
                        Some(nested) => {
                            assert_eq!(
                                nested["kind"], "union",
                                "{name}.{cname}: an anonymous struct"
                            );
                            let (size, align) = cx.record_layout(nested, ptr);
                            let members: Vec<String> = nested["fields"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|f| format!("`{}`", f["name"].as_str().unwrap()))
                                .collect();
                            let _ = writeln!(
                                out,
                                "    /// A union's bytes; its members are {}.",
                                members.join(", ")
                            );
                            let ty = format!("[{}; {}]", unit(align), size / align);
                            (ty.clone(), ty)
                        }
                        None => {
                            doc(&mut out, "    ", f);
                            match cx.ty(&parse(f["type"].as_str().unwrap())) {
                                Ok(ty) => (ty.render(""), ty.render("sys::")),
                                Err(why) => {
                                    let _ = writeln!(out, "    /// Declared as `*u8`: {why}.");
                                    ("*u8".to_string(), "*u8".to_string())
                                }
                            }
                        }
                    };
                    let _ = writeln!(out, "    pub {fname}: {rendered},");
                    info.fields.push((fname, local, cname));
                }
                out
            };
            let wide = body(8, &mut info);
            let narrow =
                body(4, &mut StructInfo { name: String::new(), only: None, fields: Vec::new() });
            let variants = variants(r, &wide, &narrow);
            for (i, (cfg, text)) in variants.iter().enumerate() {
                if i == 0 {
                    doc(&mut ffi, "", r);
                }
                // the fields are C's, in C's order: nothing is to suggest another
                let _ = write!(ffi, "{cfg}#[copy]\n#[keep_order]\npub struct {name} {{\n{text}");
                if i + 1 < variants.len() {
                    let _ = writeln!(ffi, "}}\n");
                }
            }
        }
        let _ = writeln!(ffi, "}}\n");
        if config.init {
            let values = &r["init"]["values"];
            let init = |ptr: usize| {
                let mut out = String::new();
                for (field, value) in cx.members(r, "", values, ptr) {
                    let _ = writeln!(out, "            {field}: {value},");
                }
                out
            };
            let (wide, narrow) = (init(8), init(4));
            let what = match r["init"]["macro"].as_str() {
                Some(name) => format!("Every field as `{name}` sets it."),
                None => "Every field zero: numbers 0, pointers null.".to_string(),
            };
            for (cfg, text) in variants(r, &wide, &narrow) {
                let _ = writeln!(
                    ffi,
                    "{cfg}impl {name} {{\n    /// {what}\n    pub fn init() -> {name} {{\n        {name} {{\n{text}        }}\n    }}\n}}\n"
                );
            }
        }
        structs.push(info);
    }

    // functions
    let mut inline_c = String::new();
    if let Some(inline) = &config.inline {
        let _ = writeln!(
            inline_c,
            "// Generated by crates/ebe-engine/tests/c_bindings from native/api/{}_api.json: do not\n\
             // edit. To regenerate, run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test {}`.\n\
             //\n\
             // {}'s headers define these functions inline, so the library has no symbol for\n\
             // them; each gets one here, `{}` before its name, which `src/sys/ffi.ebe` binds\n\
             // under the C name.\n",
            config.package, config.test, config.title, inline.prefix
        );
        for include in inline.includes {
            let _ = writeln!(inline_c, "#include <{include}>");
        }
        inline_c.push('\n');
    }
    let mut functions = BTreeSet::new();
    let mut skipped = Vec::new();
    // what both of two merged descriptions declare alike, then what only the desktop's
    // does, then what only the browser's does
    for side in [None, Some("desktop"), Some("web")] {
        let of_side: Vec<&Value> = api["functions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["only"].as_str() == side)
            .collect();
        if side.is_some() {
            if of_side.is_empty() {
                continue;
            }
            ffi.push('\n');
            ffi.push_str(cfg_of(side));
        }
        ffi.push_str("extern \"C\" {");
        let mut last_header = String::new();
        for f in of_side {
            let name = f["name"].as_str().unwrap();
            if let Some((_, why)) = config.not_bound.iter().find(|(n, _)| *n == name) {
                skipped.push((name.to_string(), why.to_string()));
                continue;
            }
            if f["inline"] == true && config.inline.is_none() {
                skipped.push((
                    name.to_string(),
                    "an inline function of the header, not in the library".to_string(),
                ));
                continue;
            }
            let mut params = Vec::new();
            let mut why = None;
            for (i, p) in f["params"].as_array().unwrap().iter().enumerate() {
                let pname = match p["name"].as_str().unwrap() {
                    "" => format!("arg{i}"),
                    n => ident(n),
                };
                match cx.ty(&parse(p["type"].as_str().unwrap())) {
                    Ok(Ty::Array(inner, _)) => {
                        params.push(format!("{pname}: *{}", inner.render("")))
                    }
                    Ok(ty) => params.push(format!("{pname}: {}", ty.render(""))),
                    Err(w) => why = Some(format!("takes {w}")),
                }
            }
            let ret = match cx.ty(&parse(f["return"].as_str().unwrap())) {
                Ok(Ty::Void) => String::new(),
                Ok(ty) => format!(" -> {}", ty.render("")),
                Err(w) => {
                    why = Some(format!("returns {w}"));
                    String::new()
                }
            };
            if let Some(why) = why {
                skipped.push((name.to_string(), why));
                continue;
            }
            if f["variadic"] == true {
                params.push("...".to_string());
            }
            let link_name = match (&config.inline, f["inline"] == true) {
                (Some(inline), true) => {
                    let c_params: Vec<(String, String)> = f["params"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let pname = match p["name"].as_str().unwrap() {
                                "" => format!("arg{i}"),
                                n => n.to_string(),
                            };
                            (p["type"].as_str().unwrap().to_string(), pname)
                        })
                        .collect();
                    let decls: Vec<String> =
                        c_params.iter().map(|(ty, n)| c_param(ty, n)).collect();
                    let args: Vec<&str> = c_params.iter().map(|(_, n)| n.as_str()).collect();
                    let ret = f["return"].as_str().unwrap();
                    let decls =
                        if decls.is_empty() { "void".to_string() } else { decls.join(", ") };
                    let body = if ret == "void" { "" } else { "return " };
                    let symbol = format!("{}{name}", inline.prefix);
                    let _ = writeln!(
                        inline_c,
                        "{} {symbol}({decls}) {{ {body}{name}({}); }}",
                        ret.trim_end(),
                        args.join(", ")
                    );
                    Some(symbol)
                }
                _ => None,
            };
            let file = f["header"].as_str().unwrap_or_default();
            if file != last_header {
                let _ = writeln!(ffi, "\n    // {file}");
                last_header = file.to_string();
            }
            ffi.push('\n');
            doc(&mut ffi, "    ", f);
            if let Some(symbol) = &link_name {
                let _ = writeln!(ffi, "    #[link_name(\"{symbol}\")]");
            }
            let _ = writeln!(ffi, "    pub fn {name}({}){ret};", params.join(", "));
            functions.insert(name.to_string());
        }
        ffi.push_str("}\n");
    }
    if !skipped.is_empty() {
        ffi.push_str("\n// Not declared:\n");
        for (name, why) in &skipped {
            let _ = writeln!(ffi, "// - `{name}`: {why}");
        }
    }

    // constants
    let mut enums = header(config);
    let _ = writeln!(
        enums,
        "//\n// The enumerations and the constant macros of the C API, without the C prefix: `{}`.",
        config
            .renames
            .iter()
            .map(|(from, to)| format!("{from}X` is `{to}X"))
            .collect::<Vec<_>>()
            .join("`, `")
    );
    let mut seen = BTreeSet::new();
    for e in api["enums"].as_array().unwrap().iter().filter(|_| config.typed_enums) {
        let ename = e["name"].as_str().unwrap();
        let name = renamed(config, ename);
        assert!(seen.insert(name.clone()), "two enumerations are called {name}");
        enums.push('\n');
        let platform = if let Some((_, description)) =
            config.portable_enums.iter().find(|(kind, _)| *kind == ename)
        {
            let _ = writeln!(enums, "/// {description}");
            ""
        } else {
            doc(&mut enums, "", e);
            cfg(e)
        };
        let _ = writeln!(enums, "{platform}#[copy]\npub enum {name} {{");
        for c in e["constants"].as_array().unwrap() {
            let variant = variant_name(ename, c["name"].as_str().unwrap());
            // what makes the C enumeration 32 bits wide is no value of it
            if variant == "Force32" {
                continue;
            }
            doc(&mut enums, "    ", c);
            if !cfg(c).is_empty() {
                let _ = write!(enums, "    {}", cfg(c));
            }
            let _ = writeln!(
                enums,
                "    {variant} = 0x{:08X},",
                c["value"].as_str().unwrap().parse::<u32>().unwrap()
            );
        }
        enums.push_str("}\n");
    }
    for e in api["enums"].as_array().unwrap().iter().filter(|_| !config.typed_enums) {
        let ty = enum_type(e);
        enums.push('\n');
        doc(&mut enums, "", e);
        let ename = e["name"].as_str().unwrap();
        if !ename.is_empty() {
            let _ = writeln!(enums, "// {ename}");
        }
        for c in e["constants"].as_array().unwrap() {
            let cname = c["name"].as_str().unwrap();
            let name = constant_name(config, cname);
            assert!(seen.insert(name.clone()), "two constants are called {name}");
            doc(&mut enums, "", c);
            let _ = writeln!(enums, "pub const {name}: {ty} = {};", c["value"].as_str().unwrap());
        }
    }
    // the `static const`s of the headers: flags, which C combines with `|`
    let mut group = String::new();
    for v in api["variables"].as_array().into_iter().flatten() {
        let cname = v["name"].as_str().unwrap();
        if cname.ends_with("_Force32") {
            continue;
        }
        let name = constant_name(config, cname);
        assert!(seen.insert(name.clone()), "two constants are called {name}");
        let of = v["of"].as_str().unwrap();
        if of != group {
            let _ = writeln!(enums, "\n// {of}");
            group = of.to_string();
        }
        doc(&mut enums, "", v);
        let value = v["value"].as_str().unwrap().parse::<u64>().unwrap();
        let _ = writeln!(
            enums,
            "{}pub const {name}: {} = 0x{value:08X};",
            cfg(v),
            v["type"].as_str().unwrap()
        );
    }
    let mut group = String::new();
    for c in api["constants"].as_array().unwrap() {
        let cname = c["name"].as_str().unwrap();
        let name = constant_name(config, cname);
        assert!(seen.insert(name.clone()), "two constants are called {name}");
        // a blank line between families of names: `HINT_..`, `PROP_WINDOW_..`
        let family: String = name
            .split('_')
            .take(if name.starts_with("PROP_") { 2 } else { 1 })
            .collect::<Vec<_>>()
            .join("_");
        if family != group {
            enums.push('\n');
            group = family;
        }
        let ty = c["type"].as_str().unwrap();
        let value = c["value"].as_str().unwrap();
        let (ty, value) = match ty {
            "str" => ("str".to_string(), format!("{value:?}")),
            "f32" | "f64" if value == "nan" => (ty.to_string(), format!("{ty}::NAN")),
            "f32" | "f64" => (
                ty.to_string(),
                if value.contains(['.', 'e', 'n', 'i']) {
                    value.to_string()
                } else {
                    format!("{value}.0")
                },
            ),
            _ => match config.constant_types.iter().find(|(prefix, _)| cname.starts_with(prefix)) {
                // the description is made where a `size_t` has 64 bits: its largest value
                // is another one in the browser
                Some((_, narrow)) if *narrow == "usize" && value == u64::MAX.to_string() => {
                    (narrow.to_string(), "usize::MAX".to_string())
                }
                Some((_, narrow)) => (narrow.to_string(), value.to_string()),
                None => (ty.to_string(), value.to_string()),
            },
        };
        let _ = writeln!(enums, "{}pub const {name}: {ty} = {value};", cfg(c));
    }

    let inline = config.inline.as_ref().map(|_| inline_c);
    Bindings { ffi, enums, structs, functions, skipped, inline }
}
