//! Turns the description of Dear ImGui's C API that dear_bindings writes (`dcimgui.json`)
//! into the Ebe declarations of `vendor/imgui`: `src/sys/ffi.ebe` (the functions and the
//! structs, under their C names) and `src/enums.ebe` (the enumerations as constants).
//!
//! `tests/imgui.rs` checks that the files in the repository are what this produces, and
//! rewrites them when `UPDATE_EXPECT` is set.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use serde_json::Value;

/// What the C++ side is compiled with; conditionals in the json are judged against it.
const DEFINED: &[&str] = &["IMGUI_DISABLE_OBSOLETE_FUNCTIONS"];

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
];

pub struct Bindings {
    pub ffi: String,
    pub enums: String,
    /// Every struct with a layout, for the test that compares it with C's.
    pub structs: Vec<StructInfo>,
    /// The C functions declared, by C name.
    pub functions: BTreeSet<String>,
    /// The C functions left out, with the reason.
    pub skipped: Vec<(String, String)>,
    /// The C functions the defines compile out.
    pub inactive: BTreeSet<String>,
}

pub struct StructInfo {
    pub name: String,
    pub size: usize,
    pub align: usize,
    /// (Ebe field name, its Ebe type, C member to take `offsetof` of, offset): bitfields have
    /// no member.
    pub fields: Vec<(String, String, Option<String>, usize)>,
}

#[derive(Clone, Debug)]
enum Ty {
    Void,
    /// An Ebe number type or `bool`, and its size.
    Prim(&'static str, usize),
    /// A struct whose insides C never shows.
    Opaque,
    Struct(String),
    Ptr(Box<Ty>),
    Array(Box<Ty>, usize),
    Fn(Vec<Ty>, Box<Ty>),
}

struct Cx<'a> {
    typedefs: BTreeMap<String, &'a Value>,
    enums: BTreeMap<String, &'a Value>,
    /// Structs with a layout, by name; unions too.
    structs: BTreeMap<String, &'a Value>,
    opaque: BTreeSet<String>,
    /// Size and alignment of each laid-out struct, filled in declaration order.
    layouts: BTreeMap<String, (usize, usize)>,
    /// Integer values of names an array bound may use.
    values: BTreeMap<String, i64>,
}

fn active(item: &Value) -> bool {
    try_active(item).unwrap_or_else(|| panic!("cannot judge the conditionals of {}", item["name"]))
}

/// Whether an item is compiled in; `None` for conditions on the compiler and the like.
fn try_active(item: &Value) -> Option<bool> {
    let Some(conds) = item.get("conditionals").and_then(Value::as_array) else { return Some(true) };
    let mut all = true;
    for c in conds {
        let expr = c["expression"].as_str().unwrap();
        let defined = |name: &str| DEFINED.contains(&name);
        let holds = match c["condition"].as_str().unwrap() {
            "ifdef" => defined(expr),
            "ifndef" => !defined(expr),
            cond @ ("if" | "ifnot") => {
                let name = expr.strip_prefix("defined(").and_then(|e| e.strip_suffix(')'))?;
                if name.contains(|c: char| !(c.is_alphanumeric() || c == '_')) {
                    return None;
                }
                defined(name) == (cond == "if")
            }
            other => panic!("unknown conditional `{other}`"),
        };
        all &= holds;
    }
    Some(all)
}

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("{name}_") } else { name.to_string() }
}

impl Ty {
    fn render(&self) -> String {
        match self {
            Ty::Void => "()".to_string(),
            Ty::Prim(name, _) => name.to_string(),
            Ty::Opaque => "u8".to_string(),
            Ty::Struct(name) => name.clone(),
            Ty::Ptr(inner) => match &**inner {
                Ty::Void | Ty::Opaque => "*u8".to_string(),
                Ty::Fn(..) => inner.render(),
                other => format!("*{}", other.render()),
            },
            Ty::Array(inner, n) => format!("[{}; {n}]", inner.render()),
            Ty::Fn(params, ret) => {
                let params: Vec<String> = params.iter().map(Ty::render).collect();
                match &**ret {
                    Ty::Void => format!("fn({})", params.join(", ")),
                    ret => format!("fn({}) -> {}", params.join(", "), ret.render()),
                }
            }
        }
    }
}

impl<'a> Cx<'a> {
    fn new(root: &'a Value) -> Cx<'a> {
        let mut cx = Cx {
            typedefs: BTreeMap::new(),
            enums: BTreeMap::new(),
            structs: BTreeMap::new(),
            opaque: BTreeSet::new(),
            layouts: BTreeMap::new(),
            values: BTreeMap::new(),
        };
        for t in root["typedefs"].as_array().unwrap().iter().filter(|t| active(t)) {
            cx.typedefs.insert(t["name"].as_str().unwrap().to_string(), t);
        }
        for e in root["enums"].as_array().unwrap().iter().filter(|e| active(e)) {
            cx.enums.insert(e["name"].as_str().unwrap().to_string(), e);
            for el in e["elements"].as_array().unwrap().iter().filter(|el| active(el)) {
                cx.values.insert(
                    el["name"].as_str().unwrap().to_string(),
                    el["value"].as_i64().unwrap(),
                );
            }
        }
        for d in root["defines"].as_array().unwrap().iter().filter(|d| try_active(d) == Some(true))
        {
            let Some(content) = d.get("content").and_then(Value::as_str) else { continue };
            let parsed = match content.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16).ok(),
                None => content.parse().ok(),
            };
            if let Some(v) = parsed {
                cx.values.insert(d["name"].as_str().unwrap().to_string(), v);
            }
        }
        for s in root["structs"].as_array().unwrap().iter().filter(|s| active(s)) {
            let name = s["name"].as_str().unwrap().to_string();
            if s["forward_declaration"].as_bool().unwrap() {
                if !cx.structs.contains_key(&name) {
                    cx.opaque.insert(name);
                }
            } else {
                cx.opaque.remove(&name);
                cx.structs.insert(name, s);
            }
        }
        cx
    }

    /// The type a json type description stands for; `None` when Ebe cannot say it.
    fn ty(&self, desc: &Value) -> Option<Ty> {
        Some(match desc["kind"].as_str().unwrap() {
            "Builtin" => builtin(desc["builtin_type"].as_str().unwrap()),
            "User" => self.user(desc["name"].as_str().unwrap())?,
            "Pointer" => Ty::Ptr(Box::new(self.ty(&desc["inner_type"])?)),
            "Type" => self.ty(&desc["inner_type"])?,
            "Function" => {
                let ret = self.ty(&desc["return_type"])?;
                let mut params = Vec::new();
                for p in desc["parameters"].as_array().unwrap() {
                    params.push(self.ty(p)?);
                }
                if params.iter().chain([&ret]).any(|t| matches!(t, Ty::Array(..))) {
                    return None; // C passes no arrays by value
                }
                Ty::Fn(params, Box::new(ret))
            }
            "Array" => {
                let inner = self.ty(&desc["inner_type"])?;
                match desc.get("bounds").and_then(Value::as_str) {
                    Some(bounds) => Ty::Array(Box::new(inner), self.eval(bounds) as usize),
                    None => Ty::Ptr(Box::new(inner)),
                }
            }
            other => panic!("unknown type kind `{other}`"),
        })
    }

    fn user(&self, name: &str) -> Option<Ty> {
        if name == "size_t" {
            return Some(Ty::Prim("usize", 8));
        }
        if name == "va_list" {
            return None;
        }
        if let Some(t) = self.typedefs.get(name) {
            let desc = &t["type"]["description"];
            // `signed char` is described as `char`
            if t["type"]["declaration"].as_str() == Some("signed char") {
                return Some(Ty::Prim("i8", 1));
            }
            return self.ty(desc);
        }
        if self.structs.contains_key(name) {
            return Some(Ty::Struct(name.to_string()));
        }
        if self.opaque.contains(name) {
            return Some(Ty::Opaque);
        }
        if let Some(e) = self.enums.get(name) {
            return match e.get("storage_type") {
                Some(storage) if !storage.is_null() => self.ty(&storage["description"]),
                _ => Some(Ty::Prim("i32", 4)),
            };
        }
        panic!("unknown type `{name}`")
    }

    fn size_align(&self, ty: &Ty) -> (usize, usize) {
        match ty {
            Ty::Void | Ty::Opaque => panic!("no size"),
            Ty::Prim(_, size) => (*size, *size),
            Ty::Ptr(_) | Ty::Fn(..) => (8, 8),
            Ty::Struct(name) => self.layouts[name],
            Ty::Array(inner, n) => {
                let (size, align) = self.size_align(inner);
                (size * n, align)
            }
        }
    }

    /// The value of an array bound such as `ImGuiCol_COUNT` or `(IM_UNICODE_CODEPOINT_MAX +1)/8192/8`.
    fn eval(&self, text: &str) -> i64 {
        let tokens = tokenize(text);
        let mut pos = 0;
        let value = self.expr(&tokens, &mut pos);
        assert_eq!(pos, tokens.len(), "cannot evaluate `{text}`");
        value
    }

    fn expr(&self, t: &[String], pos: &mut usize) -> i64 {
        let mut value = self.term(t, pos);
        while *pos < t.len() && (t[*pos] == "+" || t[*pos] == "-") {
            let op = t[*pos].clone();
            *pos += 1;
            let rhs = self.term(t, pos);
            value = if op == "+" { value + rhs } else { value - rhs };
        }
        value
    }

    fn term(&self, t: &[String], pos: &mut usize) -> i64 {
        let mut value = self.atom(t, pos);
        while *pos < t.len() && (t[*pos] == "*" || t[*pos] == "/") {
            let op = t[*pos].clone();
            *pos += 1;
            let rhs = self.atom(t, pos);
            value = if op == "*" { value * rhs } else { value / rhs };
        }
        value
    }

    fn atom(&self, t: &[String], pos: &mut usize) -> i64 {
        let token = t[*pos].clone();
        *pos += 1;
        if token == "(" {
            let value = self.expr(t, pos);
            assert_eq!(t[*pos], ")");
            *pos += 1;
            return value;
        }
        if let Ok(v) = token.parse() {
            return v;
        }
        *self
            .values
            .get(&token)
            .unwrap_or_else(|| panic!("unknown name `{token}` in an array bound"))
    }
}

fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c.is_alphanumeric() || c == '_' {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if !(c.is_alphanumeric() || c == '_') {
                    break;
                }
                word.push(c);
                chars.next();
            }
            tokens.push(word);
        } else {
            tokens.push(c.to_string());
            chars.next();
        }
    }
    tokens
}

fn builtin(name: &str) -> Ty {
    match name {
        "void" => Ty::Void,
        "bool" => Ty::Prim("bool", 1),
        "char" | "unsigned_char" => Ty::Prim("u8", 1),
        "short" => Ty::Prim("i16", 2),
        "unsigned_short" => Ty::Prim("u16", 2),
        "int" => Ty::Prim("i32", 4),
        "unsigned_int" => Ty::Prim("u32", 4),
        "long_long" => Ty::Prim("i64", 8),
        "unsigned_long_long" => Ty::Prim("u64", 8),
        "float" => Ty::Prim("f32", 4),
        "double" => Ty::Prim("f64", 8),
        other => panic!("unknown builtin type `{other}`"),
    }
}

fn round_up(n: usize, align: usize) -> usize {
    n.div_ceil(align) * align
}

/// `/// text` lines for a json item's attached comment, `// text` for the ones before it.
fn comments(out: &mut String, item: &Value, indent: &str, preceding: bool) {
    let Some(c) = item.get("comments") else { return };
    if preceding && let Some(lines) = c.get("preceding").and_then(Value::as_array) {
        for line in lines {
            let text = line.as_str().unwrap().trim_start_matches('/').trim_end();
            let _ = writeln!(out, "{indent}//{text}");
        }
    }
    if let Some(text) = c.get("attached").and_then(Value::as_str) {
        let text = text.trim_start_matches('/').trim();
        if !text.is_empty() {
            let _ = writeln!(out, "{indent}/// {text}");
        }
    }
}

/// `CamelCase` to `CAMEL_CASE`; digits stay with the letters before them.
fn screaming(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            if !out.ends_with('_') && !out.is_empty() {
                out.push('_');
            }
            continue;
        }
        if c.is_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if (prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower))
                && !out.ends_with('_')
            {
                out.push('_');
            }
        }
        out.extend(c.to_uppercase());
    }
    out
}

/// `ImGuiWindowFlags_NoTitleBar` to `WINDOW_FLAGS_NO_TITLE_BAR`.
pub fn constant_name(element: &str) -> String {
    let (head, tail) = element.split_once('_').unwrap_or_else(|| panic!("`{element}` has no `_`"));
    let head = head.strip_prefix("ImGui").or_else(|| head.strip_prefix("Im")).unwrap_or(head);
    format!("{}_{}", screaming(head), screaming(tail))
}

const HEADER: &str = "// Generated from native/dcimgui/dcimgui.json (dear_bindings) by\n\
// crates/ebe-engine/tests/imgui_bindings. Do not edit: change the generator and run\n\
// `UPDATE_EXPECT=1 cargo test -p ebe-engine --test imgui`.\n";

pub fn generate(json: &str) -> Bindings {
    let root: Value = serde_json::from_str(json).unwrap();
    let mut cx = Cx::new(&root);
    let mut ffi = String::new();
    ffi.push_str(HEADER);
    ffi.push_str(
        "//\n\
         // Dear ImGui's C API as dear_bindings declares it, under the C names. `char*` is `*u8`,\n\
         // flags and enumerations are `i32`, and a struct C never shows is `*u8`. The structs are\n\
         // laid out as in C, so a pointer from ImGui can be read and written through.\n\n",
    );

    // structs, in declaration order: a struct only holds the ones before it by value
    let mut infos = Vec::new();
    // anonymous unions by name: the Ebe field that stands for one, its integer, its first C member
    let mut unions: BTreeMap<String, (String, Ty, String)> = BTreeMap::new();
    // unions first: dear_bindings lists an anonymous union after the struct it sits in
    for s in root["structs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| active(s) && s["kind"].as_str() == Some("union"))
    {
        let name = s["name"].as_str().unwrap();
        let fields: Vec<(String, Ty, Option<String>)> = s["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| active(f))
            .map(|f| {
                let fname = f["name"].as_str().unwrap();
                (
                    fname.to_string(),
                    cx.ty(&f["type"]["description"]).unwrap(),
                    Some(fname.to_string()),
                )
            })
            .collect();
        if fields.is_empty() {
            continue;
        }
        // a union becomes the integer of its size and alignment, named after its members
        let mut size = 0;
        let mut align = 1;
        for (_, ty, _) in &fields {
            let (s, a) = cx.size_align(ty);
            size = size.max(s);
            align = align.max(a);
        }
        assert_eq!(size, align, "union {name}");
        let prim = match size {
            4 => "u32",
            8 => "u64",
            _ => panic!("union {name} of {size} bytes"),
        };
        let first = fields[0].2.clone().unwrap();
        let names: Vec<&str> = fields.iter().map(|f| f.0.as_str()).collect();
        let prefix = common_prefix(&names);
        let fname = if prefix.len() > 1 {
            prefix.trim_end_matches('_').to_string()
        } else {
            "value".to_string()
        };
        unions.insert(name.to_string(), (fname, Ty::Prim(prim, size), first));
        cx.layouts.insert(name.to_string(), (size, align));
    }

    for s in root["structs"].as_array().unwrap().iter().filter(|s| active(s)) {
        let name = s["name"].as_str().unwrap();
        if s["forward_declaration"].as_bool().unwrap() {
            continue;
        }
        if s["kind"].as_str() == Some("union") {
            continue;
        }
        let mut fields: Vec<(String, Ty, Option<String>, Option<&Value>)> = Vec::new();
        let mut bits: Option<(usize, usize)> = None; // (bits used, storage size) of an open bitfield unit
        for f in s["fields"].as_array().unwrap().iter().filter(|f| active(f)) {
            let fname = f["name"].as_str().unwrap();
            if f["is_anonymous"].as_bool() == Some(true) {
                let (ebe_name, prim, first) = unions[fname].clone();
                fields.push((ebe_name, prim, Some(first), Some(f)));
                continue;
            }
            let mut ty =
                cx.ty(&f["type"]["description"]).unwrap_or_else(|| panic!("field {name}.{fname}"));
            if f.get("is_array").and_then(Value::as_bool) == Some(true)
                && !matches!(ty, Ty::Array(..))
            {
                let n = cx.eval(f["array_bounds"].as_str().unwrap()) as usize;
                ty = Ty::Array(Box::new(ty), n);
            }
            if let Some(width) = f.get("width").and_then(Value::as_u64) {
                let width = width as usize;
                let (storage, _) = cx.size_align(&ty);
                match &mut bits {
                    Some((used, size)) if *size == storage && *used + width <= storage * 8 => {
                        *used += width;
                        let last = fields.last_mut().unwrap();
                        last.0 = format!("{}_{fname}", last.0);
                    }
                    _ => {
                        bits = Some((width, storage));
                        fields.push((format!("Bits_{fname}"), ty, None, Some(f)));
                    }
                }
                continue;
            }
            bits = None;
            fields.push((ident(fname), ty, Some(fname.to_string()), Some(f)));
        }

        let mut offset = 0;
        let mut align = 1;
        let mut info = StructInfo { name: name.to_string(), size: 0, align: 0, fields: Vec::new() };
        comments(&mut ffi, s, "", true);
        let _ = writeln!(ffi, "#[copy]\npub struct {name} {{");
        for (fname, ty, member, f) in &fields {
            let (size, a) = cx.size_align(ty);
            let rendered = ty.render();
            offset = round_up(offset, a);
            align = align.max(a);
            if let Some(f) = f {
                comments(&mut ffi, f, "    ", false);
            }
            if member.is_none() {
                let _ = writeln!(
                    ffi,
                    "    /// Bitfields, from the lowest bit: {}.",
                    bitfield_doc(s, fname)
                );
            }
            let _ = writeln!(ffi, "    pub {fname}: {rendered},");
            info.fields.push((fname.clone(), rendered.clone(), member.clone(), offset));
            offset += size;
        }
        let _ = writeln!(ffi, "}}\n");
        let size = round_up(offset, align);
        info.size = size;
        info.align = align;
        cx.layouts.insert(name.to_string(), (size, align));
        infos.push(info);
    }

    // functions
    let mut functions = BTreeSet::new();
    let mut skipped = Vec::new();
    let mut inactive = BTreeSet::new();
    ffi.push_str("extern \"C\" {\n");
    let mut first = true;
    for f in root["functions"].as_array().unwrap() {
        let name = f["name"].as_str().unwrap();
        if !active(f) {
            inactive.insert(name.to_string());
            continue;
        }
        let ret = cx.ty(&f["return_type"]["description"]);
        let mut params = Vec::new();
        let mut variadic = false;
        let mut unsupported = None;
        for a in f["arguments"].as_array().unwrap() {
            if a["is_varargs"].as_bool() == Some(true) {
                variadic = true;
                continue;
            }
            let aname = a["name"].as_str().unwrap();
            let aname = if aname == "self" { "this".to_string() } else { ident(aname) };
            match cx.ty(&a["type"]["description"]) {
                Some(ty) => {
                    let ty = match ty {
                        Ty::Array(inner, _) => Ty::Ptr(inner),
                        ty => ty,
                    };
                    params.push(format!("{aname}: {}", ty.render()));
                }
                None => unsupported = Some(a["type"]["declaration"].as_str().unwrap().to_string()),
            }
        }
        let Some(ret) = ret else {
            skipped.push((name.to_string(), "its return type".to_string()));
            continue;
        };
        if let Some(what) = unsupported {
            skipped.push((name.to_string(), format!("takes a `{what}`")));
            continue;
        }
        if variadic {
            params.push("...".to_string());
        }
        if !first {
            ffi.push('\n');
        }
        first = false;
        comments(&mut ffi, f, "    ", false);
        let ret = match ret {
            Ty::Void => String::new(),
            ret => format!(" -> {}", ret.render()),
        };
        let _ = writeln!(ffi, "    pub fn {name}({}){ret};", params.join(", "));
        functions.insert(name.to_string());
    }
    ffi.push_str("}\n");

    // enumerations
    let mut enums = String::new();
    enums.push_str(HEADER);
    enums.push_str(
        "//\n\
         // ImGui's enumerations as constants: `ImGuiWindowFlags_NoTitleBar` is\n\
         // `WINDOW_FLAGS_NO_TITLE_BAR`, `ImGuiCol_Text` is `COL_TEXT`, `ImGuiKey_Escape` is\n\
         // `KEY_ESCAPE`. ImGui's own internal values, and those ending in `_`, are left out.\n",
    );
    let mut seen = BTreeSet::new();
    for e in root["enums"].as_array().unwrap().iter().filter(|e| active(e)) {
        let ty = match e.get("storage_type") {
            Some(storage) if !storage.is_null() => cx.ty(&storage["description"]).unwrap().render(),
            _ => "i32".to_string(),
        };
        enums.push('\n');
        comments(&mut enums, e, "", true);
        let _ = writeln!(enums, "// {}", e["name"].as_str().unwrap().trim_end_matches('_'));
        for el in e["elements"].as_array().unwrap() {
            let cname = el["name"].as_str().unwrap();
            if !active(el) || el["is_internal"].as_bool() == Some(true) || cname.ends_with('_') {
                continue;
            }
            let name = constant_name(cname);
            assert!(seen.insert(name.clone()), "two constants are called {name}");
            let mut value = el["value"].as_i64().unwrap();
            if ty == "i32" && value > i32::MAX as i64 {
                value = value as u32 as i32 as i64;
            }
            comments(&mut enums, el, "", false);
            let _ = writeln!(enums, "pub const {name}: {ty} = {value};");
        }
    }

    Bindings { ffi, enums, structs: infos, functions, skipped, inactive }
}

fn common_prefix<'s>(names: &[&'s str]) -> &'s str {
    let first = names[0];
    let mut len = first.len();
    for n in &names[1..] {
        len = len.min(first.bytes().zip(n.bytes()).take_while(|(a, b)| a == b).count());
    }
    &first[..len]
}

/// `Colored (1), Visible (1), ...` for the bitfield unit whose Ebe name is `fname`.
fn bitfield_doc(s: &Value, fname: &str) -> String {
    let members: Vec<&str> = fname.trim_start_matches("Bits_").split('_').collect();
    let mut parts = Vec::new();
    for f in s["fields"].as_array().unwrap() {
        let n = f["name"].as_str().unwrap();
        if members.contains(&n)
            && let Some(w) = f.get("width").and_then(Value::as_u64)
        {
            parts.push(format!("`{n}` ({w})"));
        }
    }
    parts.join(", ")
}
