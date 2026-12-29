//! Describes the C API of a library (SDL and its satellites, Box3D) as JSON, from what clang
//! makes of the headers, so that the generator in `mod.rs` never has to parse C.
//!
//! The functions, structs, unions, enumerations and typedefs come from `clang -Xclang
//! -ast-dump=json`, keeping the declarations whose names carry the library's prefixes. The
//! values of the enumeration constants and of the object-like macros come from a C program
//! that prints each of them: a macro that is not a constant expression does not compile and
//! is left out. A `static const` of the headers (WebGPU's flags) is a constant too, and a
//! macro that initializes a struct (WebGPU's `WGPU_.._INIT`) gives the struct's description
//! the value of every member. Run on macOS when the library is updated (see `dump_api` in
//! `tests/sdl3.rs`, `tests/box3d.rs` and `tests/wgpu.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

/// One library's headers, as the dump sees them.
pub struct Library<'a> {
    /// The headers the program includes, as `#include <..>` names.
    pub includes: &'a [&'a str],
    /// `-I` directories.
    pub search: Vec<PathBuf>,
    /// The directories of the library's own headers, where functions are attributed to files.
    pub headers: Vec<PathBuf>,
    /// Prefixes of the names that belong to the library.
    pub prefixes: &'a [&'a str],
    /// Macros that look constant but depend on the system the dump runs on, by prefix.
    pub platform: &'a [&'a str],
    /// C lines before the includes.
    pub prologue: &'a str,
    /// What comes before a function's declaration in the headers (`SDLCALL`, `B3_API`): the
    /// function named before the next `(` is declared in that header.
    pub marker: &'a str,
    /// What the definition of a macro that initializes a struct starts with, before the
    /// struct's name and a comma (`_wgpu_MAKE_INIT_STRUCT(`). Empty: the library has none.
    pub init_marker: &'a str,
}

fn owned(lib: &Library, name: &str) -> bool {
    lib.prefixes.iter().any(|p| name.starts_with(p))
}

fn cc() -> String {
    std::env::var("CC").unwrap_or_else(|_| "cc".to_string())
}

fn search_args(lib: &Library, cmd: &mut Command) {
    for dir in &lib.search {
        cmd.arg("-I").arg(dir);
    }
}

fn prologue(lib: &Library) -> String {
    let mut c = lib.prologue.to_string();
    for include in lib.includes {
        c.push_str(&format!("#include <{include}>\n"));
    }
    c
}

pub fn dump(lib: &Library, scratch: &Path) -> String {
    std::fs::create_dir_all(scratch).unwrap();
    let source = scratch.join("api.c");
    std::fs::write(&source, prologue(lib)).unwrap();
    let mut cmd = Command::new(cc());
    cmd.args(["-fsyntax-only", "-Xclang", "-ast-dump=json", "-fparse-all-comments"]);
    search_args(lib, &mut cmd);
    let out = cmd.arg(&source).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let ast: Value = serde_json::from_slice(&out.stdout).unwrap();

    let mut api = Api::default();
    let decls = ast["inner"].as_array().unwrap();
    for (i, decl) in decls.iter().enumerate() {
        api.top_level(lib, decl, decls.get(i + 1));
    }
    let macros = macro_definitions(lib, scratch);
    api.macros_in_order = candidate_macros(lib, &macros);
    let values = evaluate(lib, scratch, &api);
    for v in &mut api.variables {
        let name = v["name"].as_str().unwrap().to_string();
        let (ty, value) = values.get(&name).unwrap_or_else(|| panic!("no value for {name}"));
        v["type"] = json!(ty);
        v["value"] = json!(value);
    }
    initial_values(lib, scratch, &mut api, &macros);
    for e in &mut api.enums {
        for c in e["constants"].as_array_mut().unwrap() {
            let name = c["name"].as_str().unwrap().to_string();
            let (_, value) = values.get(&name).unwrap_or_else(|| panic!("no value for {name}"));
            c["value"] = json!(value);
        }
    }
    let enum_constants: BTreeSet<String> = api
        .enums
        .iter()
        .flat_map(|e| {
            e["constants"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap().to_string())
        })
        .collect();
    let constants: Vec<Value> = api
        .macros_in_order
        .iter()
        .filter(|name| !enum_constants.contains(*name))
        .filter_map(|name| {
            values.get(name).map(|(ty, value)| json!({"name": name, "type": ty, "value": value}))
        })
        .collect();

    let mut headers = BTreeMap::new();
    for dir in &lib.headers {
        function_headers(dir, lib.marker, &mut headers);
    }
    for f in &mut api.functions {
        let name = f["name"].as_str().unwrap();
        if let Some(header) = headers.get(name) {
            f["header"] = json!(header);
        }
    }
    let mut doc = json!({
        "typedefs": api.typedefs,
        "records": api.records,
        "enums": api.enums,
        "functions": api.functions,
        "constants": constants,
    });
    if !api.variables.is_empty() {
        doc["variables"] = json!(api.variables);
    }
    let mut text = serde_json::to_string_pretty(&doc).unwrap();
    text.push('\n');
    text
}

#[derive(Default)]
struct Api {
    typedefs: Vec<Value>,
    records: Vec<Value>,
    /// Index into `records` by name, so a definition replaces an earlier forward declaration.
    record_index: BTreeMap<String, usize>,
    enums: Vec<Value>,
    functions: Vec<Value>,
    /// The `static const` values of the headers.
    variables: Vec<Value>,
    /// Object-like macros of the library, by name.
    macros_in_order: Vec<String>,
}

/// The first paragraph of a declaration's documentation comment.
fn doc(node: &Value) -> Option<String> {
    let full = node["inner"].as_array()?.iter().find(|n| n["kind"] == "FullComment")?;
    for para in full["inner"].as_array()?.iter().filter(|n| n["kind"] == "ParagraphComment") {
        let mut text = String::new();
        collect_text(para, &mut text);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        // `@{` and `@}` open and close a group of declarations for Doxygen, in a comment
        // that clang reads as the start of the next declaration's
        if !text.is_empty() && text != "@ {" && text != "@ }" {
            return Some(text);
        }
    }
    None
}

fn collect_text(node: &Value, out: &mut String) {
    match node["kind"].as_str() {
        Some("TextComment") => {
            out.push_str(node["text"].as_str().unwrap_or_default());
            out.push(' ');
        }
        Some("InlineCommandComment") => {
            for arg in node["args"].as_array().into_iter().flatten() {
                out.push_str(arg.as_str().unwrap_or_default());
                out.push(' ');
            }
        }
        _ => {}
    }
    for child in node["inner"].as_array().into_iter().flatten() {
        collect_text(child, out);
    }
}

fn qual_type(node: &Value) -> String {
    node["type"]["qualType"].as_str().unwrap().to_string()
}

fn anonymous(ty: &str) -> bool {
    ty.contains("(unnamed") || ty.contains("(anonymous")
}

/// The fields of a struct or union definition; an anonymous struct or union defined inside it
/// goes with the field of its type.
fn fields(record: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let mut nested: Option<Value> = None;
    for child in record["inner"].as_array().into_iter().flatten() {
        match child["kind"].as_str() {
            Some("RecordDecl") if child["completeDefinition"] == true => {
                nested = Some(json!({"kind": child["tagUsed"], "fields": fields(child)}));
            }
            Some("FieldDecl") => {
                let ty = qual_type(child);
                let mut field = json!({"name": child["name"], "type": ty});
                if child["isBitfield"] == true {
                    field["bitfield"] = json!(true);
                    // the width, a constant expression clang has evaluated
                    if let Some(bits) = child["inner"][0]["value"].as_str() {
                        field["bits"] = json!(bits.parse::<u64>().unwrap());
                    }
                }
                if anonymous(&ty) {
                    let record = nested.take().expect("an anonymous record before its field");
                    field["type"] = record["kind"].clone();
                    field["record"] = record;
                }
                if let Some(d) = doc(child) {
                    field["doc"] = json!(d);
                }
                out.push(field);
            }
            _ => {}
        }
    }
    out
}

impl Api {
    fn top_level(&mut self, lib: &Library, decl: &Value, next: Option<&Value>) {
        let mut name = decl["name"].as_str().unwrap_or_default();
        // `typedef struct { .. } b3Name;` names the struct in the typedef after it
        if name.is_empty()
            && decl["kind"] == "RecordDecl"
            && let Some(n) = next.filter(|n| {
                // clang calls the struct by the typedef's name, or unnamed
                let ty = qual_type(n);
                let tag = ty.trim_start_matches("struct ").trim_start_matches("union ");
                n["kind"] == "TypedefDecl" && (anonymous(&ty) || n["name"].as_str() == Some(tag))
            })
        {
            name = n["name"].as_str().unwrap_or_default();
        }
        match decl["kind"].as_str().unwrap_or_default() {
            "FunctionDecl" if owned(lib, name) => {
                let ty = qual_type(decl);
                let ret = ty[..ty.find('(').unwrap()].trim().to_string();
                let params: Vec<Value> = decl["inner"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|n| n["kind"] == "ParmVarDecl")
                    .map(
                        |p| json!({"name": p["name"].as_str().unwrap_or(""), "type": qual_type(p)}),
                    )
                    .collect();
                let mut f = json!({"name": name, "return": ret, "params": params});
                if decl["variadic"] == true {
                    f["variadic"] = json!(true);
                }
                if decl["inline"] == true || decl["storageClass"] == "static" {
                    f["inline"] = json!(true);
                }
                if let Some(d) = doc(decl) {
                    f["doc"] = json!(d);
                }
                // a function declared twice is described once
                if !self.functions.iter().any(|g| g["name"] == name) {
                    self.functions.push(f);
                }
            }
            "RecordDecl" if owned(lib, name) => {
                let complete = decl["completeDefinition"] == true;
                let mut r = json!({"name": name, "kind": decl["tagUsed"]});
                if complete {
                    r["fields"] = json!(fields(decl));
                } else {
                    r["opaque"] = json!(true);
                }
                if let Some(d) = doc(decl) {
                    r["doc"] = json!(d);
                }
                match self.record_index.get(name) {
                    Some(&i) => {
                        if complete {
                            if self.records[i].get("doc").is_some() && r.get("doc").is_none() {
                                r["doc"] = self.records[i]["doc"].clone();
                            }
                            self.records[i] = r;
                        }
                    }
                    None => {
                        self.record_index.insert(name.to_string(), self.records.len());
                        self.records.push(r);
                    }
                }
            }
            "EnumDecl" => {
                // `typedef enum { .. } SDL_Name;` names the enumeration in the typedef after it
                let name = if name.is_empty() {
                    match next {
                        Some(n) if n["kind"] == "TypedefDecl" && anonymous(&qual_type(n)) => {
                            n["name"].as_str().unwrap_or_default()
                        }
                        _ => "",
                    }
                } else {
                    name
                };
                // clang gives a constant without a comment the one of the constant before it
                // (only a comma is between them): a comment is the first constant's it is on
                let mut last_doc = None;
                let constants: Vec<Value> = decl["inner"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|n| n["kind"] == "EnumConstantDecl")
                    .map(|c| {
                        let mut v = json!({"name": c["name"]});
                        let d = doc(c);
                        if let Some(d) = d.as_ref().filter(|_| d != last_doc) {
                            v["doc"] = json!(d);
                        }
                        last_doc = d;
                        v
                    })
                    .collect();
                if constants.is_empty()
                    || !constants.iter().any(|c| owned(lib, c["name"].as_str().unwrap()))
                {
                    return;
                }
                let mut e = json!({"name": name, "constants": constants});
                if let Some(t) = decl["fixedUnderlyingType"]["qualType"].as_str() {
                    e["underlying"] = json!(t);
                }
                if let Some(d) = doc(decl) {
                    e["doc"] = json!(d);
                }
                self.enums.push(e);
            }
            "VarDecl" if owned(lib, name) && decl["storageClass"] == "static" => {
                let ty = qual_type(decl);
                let Some(ty) = ty.strip_prefix("const ") else { return };
                let mut v = json!({"name": name, "of": ty});
                if let Some(d) = doc(decl) {
                    v["doc"] = json!(d);
                }
                self.variables.push(v);
            }
            "TypedefDecl" if owned(lib, name) => {
                let ty = qual_type(decl);
                // `typedef struct SDL_Window SDL_Window;` adds nothing to the struct
                let tag = ty
                    .trim_start_matches("struct ")
                    .trim_start_matches("union ")
                    .trim_start_matches("enum ");
                if tag == name && ty != name {
                    if let Some(d) = doc(decl)
                        && let Some(&i) = self.record_index.get(name)
                        && self.records[i].get("doc").is_none()
                    {
                        self.records[i]["doc"] = json!(d);
                    }
                    if let Some(d) = doc(decl)
                        && let Some(e) = self.enums.iter_mut().rev().find(|e| e["name"] == name)
                        && e.get("doc").is_none()
                    {
                        e["doc"] = json!(d);
                    }
                    return;
                }
                // the struct or union it names is described as a record of that name
                if anonymous(&ty) && (ty.starts_with("struct") || ty.starts_with("union")) {
                    return;
                }
                let ty = if anonymous(&ty) {
                    if ty.starts_with("enum") { "enum".to_string() } else { ty }
                } else {
                    ty
                };
                let mut t = json!({"name": name, "type": ty});
                if let Some(d) = doc(decl) {
                    t["doc"] = json!(d);
                }
                self.typedefs.push(t);
            }
            _ => {}
        }
    }
}

/// The header each function is declared in, from `marker .. name(` in the header files.
fn function_headers(dir: &Path, marker: &str, out: &mut BTreeMap<String, String>) {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    for file in files.iter().filter(|f| f.extension().is_some_and(|e| e == "h")) {
        let text = std::fs::read_to_string(file).unwrap();
        let header = file.file_name().unwrap().to_string_lossy().to_string();
        let mut rest = text.as_str();
        while let Some(at) = rest.find(marker) {
            rest = &rest[at + marker.len()..];
            let Some(open) = rest.find(['(', ';', '\n']) else { break };
            if !rest[open..].starts_with('(') {
                continue;
            }
            let before = rest[..open].trim_end();
            let name: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            if !name.is_empty() {
                out.entry(name).or_insert_with(|| header.clone());
            }
        }
    }
}

/// Every object-like macro the headers define, with its definition, from `cc -dM -E`.
fn macro_definitions(lib: &Library, scratch: &Path) -> Vec<(String, String)> {
    let source = scratch.join("macros.c");
    std::fs::write(&source, prologue(lib)).unwrap();
    let mut cmd = Command::new(cc());
    cmd.args(["-dM", "-E"]);
    search_args(lib, &mut cmd);
    let out = cmd.arg(&source).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut macros = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some(rest) = line.strip_prefix("#define ") else { continue };
        let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        let value = rest[name.len()..].trim();
        // function-like macros and empty ones are no constants
        if rest[name.len()..].starts_with('(') || value.is_empty() {
            continue;
        }
        macros.push((name, value.to_string()));
    }
    macros.sort();
    macros
}

/// The struct a macro initializes, when its definition starts with the library's marker.
fn initialized<'m>(lib: &Library, definition: &'m str) -> Option<&'m str> {
    if lib.init_marker.is_empty() {
        return None;
    }
    let rest = definition.strip_prefix(lib.init_marker)?;
    Some(rest[..rest.find(',')?].trim())
}

/// The macros of the library that might be constants.
fn candidate_macros(lib: &Library, macros: &[(String, String)]) -> Vec<String> {
    macros
        .iter()
        // include guards are no constants, and a struct's initializer is described with it
        .filter(|(name, value)| {
            !name.ends_with("_h_") && !name.ends_with("_H") && initialized(lib, value).is_none()
        })
        .filter(|(name, _)| owned(lib, name) && !lib.platform.iter().any(|p| name.starts_with(p)))
        .map(|(name, _)| name.clone())
        .collect()
}

const EVALUATOR: &str = r#"
#include <stdio.h>
static void es(const char *n, const char *v, int s, int z) {
    printf("%s str ", n);
    for (const char *p = v; *p; p++) printf("%02x", (unsigned char)*p);
    printf("\n");
}
static void ef(const char *n, double v, int s, int z) { printf("%s %s %.17g\n", n, z == 4 ? "f32" : "f64", v); }
static void ei(const char *n, unsigned long long v, int s, int z) {
    if (s) printf("%s i%d %lld\n", n, z * 8, (long long)v);
    else printf("%s u%d %llu\n", n, z * 8, v);
}
#define SIGNED(x) _Generic((x), signed char: 1, short: 1, int: 1, long: 1, long long: 1, default: 0)
#define E(x) _Generic((x), char *: es, const char *: es, float: ef, double: ef, default: ei)(#x, (x), SIGNED(x), (int)sizeof(x));
int main(void) {
"#;

/// Name to (type, value) of every enumeration constant, and of every macro that compiles as a
/// constant. Strings come back hex-encoded from the program and are decoded here.
fn evaluate(lib: &Library, scratch: &Path, api: &Api) -> BTreeMap<String, (String, String)> {
    let mut names: Vec<String> = api
        .enums
        .iter()
        .flat_map(|e| {
            e["constants"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap().to_string())
        })
        .collect();
    names.extend(api.variables.iter().map(|v| v["name"].as_str().unwrap().to_string()));
    names.extend(api.macros_in_order.iter().cloned());
    let mut seen = BTreeSet::new();
    names.retain(|n| seen.insert(n.clone()));

    let exe = scratch.join(format!("evaluate{}", std::env::consts::EXE_SUFFIX));
    let source = scratch.join("evaluate.c");
    let mut dropped: BTreeSet<String> = BTreeSet::new();
    let first_line = prologue(lib).lines().count() + EVALUATOR.lines().count() + 1;
    for _ in 0..20 {
        let kept: Vec<&String> = names.iter().filter(|n| !dropped.contains(*n)).collect();
        let mut c = prologue(lib);
        c.push_str(EVALUATOR);
        for name in &kept {
            c.push_str(&format!("E({name})\n"));
        }
        c.push_str("return 0;\n}\n");
        std::fs::write(&source, &c).unwrap();
        let mut cmd = Command::new(cc());
        cmd.args(["-w", "-ferror-limit=0"]);
        search_args(lib, &mut cmd);
        let out = cmd.arg(&source).arg("-o").arg(&exe).output().unwrap();
        if out.status.success() {
            let run = Command::new(&exe).output().unwrap();
            assert!(run.status.success());
            return String::from_utf8_lossy(&run.stdout)
                .lines()
                .map(|line| {
                    let mut parts = line.splitn(3, ' ');
                    let (name, ty, value) =
                        (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap_or(""));
                    let value = if ty == "str" { decode_hex(value) } else { value.to_string() };
                    (name.to_string(), (ty.to_string(), value))
                })
                .collect();
        }
        // drop the lines the compiler complains about, and try again
        let stderr = String::from_utf8_lossy(&out.stderr);
        let file = source.to_string_lossy().to_string();
        let mut any = false;
        for line in stderr.lines().filter(|l| l.contains(": error:")) {
            let Some(rest) = line.strip_prefix(&format!("{file}:")) else { continue };
            let Some(number) = rest.split(':').next().and_then(|n| n.parse::<usize>().ok()) else {
                continue;
            };
            if number >= first_line && number - first_line < kept.len() {
                dropped.insert(kept[number - first_line].clone());
                any = true;
            }
        }
        assert!(any, "the evaluator does not compile, and not because of a macro:\n{stderr}");
    }
    panic!("the evaluator still does not compile");
}

const INITIAL: &str = r#"
#include <stdio.h>
#include <string.h>
static void lf(const char *n, const void *p, int z, int s) {
    double v;
    if (z == 4) { float f; memcpy(&f, p, 4); v = f; } else memcpy(&v, p, 8);
    printf("%s %.17g\n", n, v);
}
static void li(const char *n, const void *p, int z, int s) {
    unsigned long long v = 0;
    memcpy(&v, p, z);
    if (s && z < 8) v = (unsigned long long)((long long)(v << (64 - z * 8)) >> (64 - z * 8));
    if (s) printf("%s %lld\n", n, (long long)v);
    else printf("%s %llu\n", n, v);
}
#define SIGNED(x) _Generic((x), signed char: 1, short: 1, int: 1, long: 1, long long: 1, default: 0)
#define L(n, x) _Generic((x), float: lf, double: lf, default: li)(n, &(x), (int)sizeof(x), SIGNED(x));
int main(void) {
"#;

/// The struct or union a member's type is, by value, through typedefs.
fn record_of<'a>(api: &'a Api, ty: &str) -> Option<&'a Value> {
    let mut ty = ty.to_string();
    loop {
        if ty.contains(['*', '(', '[']) {
            return None;
        }
        let mut base = ty.trim();
        for word in ["const ", "struct ", "union "] {
            base = base.strip_prefix(word).unwrap_or(base).trim_start();
        }
        if let Some(&i) = api.record_index.get(base) {
            return api.records[i].get("fields").map(|_| &api.records[i]);
        }
        ty = api.typedefs.iter().find(|t| t["name"] == base)?["type"].as_str()?.to_string();
    }
}

/// The members of a struct that hold one value, as C paths (`label.length`): those of the
/// structs inside it too, and nothing of a union or an array.
fn leaves(api: &Api, fields: &[Value], prefix: &str, out: &mut Vec<String>) {
    for f in fields {
        let Some(name) = f["name"].as_str() else { continue };
        let path = format!("{prefix}{name}");
        let nested = match f.get("record") {
            Some(r) => Some(r),
            None => record_of(api, f["type"].as_str().unwrap()),
        };
        match nested {
            Some(r) if r["kind"] == "struct" => {
                leaves(api, r["fields"].as_array().unwrap(), &format!("{path}."), out)
            }
            Some(_) => {}
            None if f["type"].as_str().unwrap().contains('[') || f["bitfield"] == true => {}
            None => out.push(path),
        }
    }
}

/// Gives each struct that a macro of the library initializes an `init`: the macro, and the
/// value it sets every member to, as a number (a pointer is its address, so 0 when null).
fn initial_values(lib: &Library, scratch: &Path, api: &mut Api, macros: &[(String, String)]) {
    let mut c = prologue(lib);
    c.push_str(INITIAL);
    let mut found = Vec::new();
    for (name, definition) in macros {
        let Some(ty) = initialized(lib, definition) else { continue };
        let Some(&i) = api.record_index.get(ty) else { continue };
        let Some(fields) = api.records[i]["fields"].as_array() else { continue };
        let mut paths = Vec::new();
        leaves(api, fields, "", &mut paths);
        c.push_str(&format!("{{ {ty} v = {name};\n"));
        for path in paths {
            c.push_str(&format!("L(\"{ty} {path}\", v.{path})\n"));
        }
        c.push_str("}\n");
        found.push((i, name));
    }
    if found.is_empty() {
        return;
    }
    for (i, name) in found {
        api.records[i]["init"] = json!({"macro": name, "values": {}});
    }
    c.push_str("return 0;\n}\n");
    let source = scratch.join("initial.c");
    let exe = scratch.join(format!("initial{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, &c).unwrap();
    let mut cmd = Command::new(cc());
    cmd.arg("-w");
    search_args(lib, &mut cmd);
    let out = cmd.arg(&source).arg("-o").arg(&exe).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let run = Command::new(&exe).output().unwrap();
    assert!(run.status.success());
    for line in String::from_utf8_lossy(&run.stdout).lines() {
        let mut parts = line.splitn(3, ' ');
        let (ty, path, value) =
            (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
        let i = api.record_index[ty];
        api.records[i]["init"]["values"][path] = json!(value);
    }
}

fn decode_hex(text: &str) -> String {
    let bytes: Vec<u8> = (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    String::from_utf8(bytes).unwrap()
}
