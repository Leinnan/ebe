//! Turns raylib's description of its own API (`raylib_api.json` and `rlgl_api.json`, which
//! raylib's `tools/rlparser` writes from `raylib.h` and `rlgl.h`) into the C declarations of
//! `vendor/raylib`: `src/ffi.ebe` (every function, under its C name), `src/structs.ebe` (the
//! structs, laid out as in C) and `src/enums.ebe` (the enumerations and number defines as
//! constants).
//!
//! `tests/raylib.rs` checks that the files in the repository are what this produces, and
//! rewrites them when `UPDATE_EXPECT` is set.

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
    "send",
    "sync",
];

/// Typedefs that only rename a struct: the struct's own name stands for them.
const RENAMES: &[(&str, &str)] = &[
    ("Texture2D", "Texture"),
    ("TextureCubemap", "Texture"),
    ("RenderTexture2D", "RenderTexture"),
    ("Camera", "Camera3D"),
];

/// Structs whose insides C keeps to itself, and rlgl's batch structs, whose fields depend on
/// the graphics API raylib is built for: they are only passed by pointer.
const OPAQUE: &[&str] =
    &["rAudioBuffer", "rAudioProcessor", "rlVertexBuffer", "rlDrawCall", "rlRenderBatch"];

/// Enumerations whose values are bit flags passed as `unsigned int`.
const UNSIGNED_ENUMS: &[&str] = &["ConfigFlags", "Gesture"];

pub struct Bindings {
    pub ffi: String,
    pub structs: String,
    pub enums: String,
    pub layouts: Vec<StructInfo>,
    /// The C functions declared, by C name.
    pub functions: BTreeSet<String>,
    /// The C functions left out, with the reason.
    pub skipped: Vec<(String, String)>,
}

pub struct StructInfo {
    pub name: String,
    pub size: usize,
    pub align: usize,
    /// (Ebe field name, C member, offset).
    pub fields: Vec<(String, String, usize)>,
}

#[derive(Clone, Debug)]
enum Ty {
    Void,
    /// An Ebe number type or `bool`, and its size.
    Prim(&'static str, usize),
    Opaque,
    Struct(String),
    Ptr(Box<Ty>),
    Array(Box<Ty>, usize),
    Fn(Vec<Ty>, Box<Ty>),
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

struct Cx {
    structs: BTreeSet<String>,
    /// `typedef Transform *ModelAnimPose;` and the like: what the name stands for, as C.
    aliases: BTreeMap<String, String>,
    /// Function pointer typedefs: their C return type and parameter types.
    callbacks: BTreeMap<String, (String, Vec<String>)>,
    enums: BTreeSet<String>,
    layouts: BTreeMap<String, (usize, usize)>,
}

/// Why Ebe cannot say a C type.
type Unsaid = String;

impl Cx {
    /// The type a C declaration such as `const unsigned char *` or `float[4]` stands for.
    fn ty(&self, c: &str) -> Result<Ty, Unsaid> {
        let c = c.trim();
        if let Some(open) = c.find('[') {
            let n: usize =
                c[open + 1..c.len() - 1].trim().parse().map_err(|_| format!("array `{c}`"))?;
            return Ok(Ty::Array(Box::new(self.ty(&c[..open])?), n));
        }
        if let Some(inner) = c.strip_suffix('*') {
            return Ok(Ty::Ptr(Box::new(self.ty(inner)?)));
        }
        let c = c.strip_prefix("const ").unwrap_or(c).trim();
        Ok(match c {
            "void" => Ty::Void,
            "bool" => Ty::Prim("bool", 1),
            "char" | "unsigned char" => Ty::Prim("u8", 1),
            "short" => Ty::Prim("i16", 2),
            "unsigned short" => Ty::Prim("u16", 2),
            "int" => Ty::Prim("i32", 4),
            "unsigned int" => Ty::Prim("u32", 4),
            "long long" => Ty::Prim("i64", 8),
            "unsigned long long" => Ty::Prim("u64", 8),
            "float" => Ty::Prim("f32", 4),
            "double" => Ty::Prim("f64", 8),
            "long" | "unsigned long" => {
                return Err("a C `long`, whose size differs between systems".to_string());
            }
            "va_list" => return Err("a `va_list`".to_string()),
            name => {
                if let Some((_, to)) = RENAMES.iter().find(|(from, _)| *from == name) {
                    return Ok(Ty::Struct(to.to_string()));
                }
                if let Some(to) = self.aliases.get(name) {
                    return self.ty(to);
                }
                if let Some((ret, params)) = self.callbacks.get(name) {
                    let ret = self.ty(ret)?;
                    let params =
                        params.iter().map(|p| self.ty(p)).collect::<Result<Vec<_>, _>>()?;
                    if params.iter().chain([&ret]).any(|t| matches!(t, Ty::Struct(_))) {
                        return Err(format!("`{name}`, a callback that passes a struct by value"));
                    }
                    return Ok(Ty::Fn(params, Box::new(ret)));
                }
                if OPAQUE.contains(&name) {
                    return Ok(Ty::Opaque);
                }
                if self.structs.contains(name) {
                    return Ok(Ty::Struct(name.to_string()));
                }
                if self.enums.contains(name) {
                    return Ok(Ty::Prim("i32", 4));
                }
                panic!("unknown C type `{name}`")
            }
        })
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
}

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("{name}_") } else { name.to_string() }
}

/// `fileName` to `file_name`, `rotationAxis` to `rotation_axis`, `posX` to `pos_x`.
fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let prev_lower =
                i > 0 && (chars[i - 1].is_lowercase() || chars[i - 1].is_ascii_digit());
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            let prev_upper = i > 0 && chars[i - 1].is_uppercase();
            if i > 0 && (prev_lower || (prev_upper && next_lower)) && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    ident(&out)
}

fn round_up(n: usize, align: usize) -> usize {
    n.div_ceil(align) * align
}

fn doc(out: &mut String, indent: &str, text: Option<&str>) {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return };
    let text = text.trim_end_matches('.');
    let mut chars = text.chars();
    let first = chars.next().unwrap().to_uppercase().collect::<String>();
    let _ = writeln!(out, "{indent}/// {first}{}.", chars.as_str());
}

const HEADER: &str = "// Generated from native/api/raylib_api.json and native/api/rlgl_api.json (raylib's\n\
// tools/rlparser run on raylib.h and rlgl.h) by crates/ebe-engine/tests/raylib_bindings.\n\
// Do not edit: change the generator and run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test raylib`.\n";

/// The bindings for raylib (`raylib`) and rlgl (`rlgl`), from their json descriptions.
pub fn generate(raylib: &str, rlgl: &str) -> Bindings {
    let apis: Vec<Value> =
        [raylib, rlgl].iter().map(|text| serde_json::from_str(text).unwrap()).collect();
    let mut cx = Cx {
        structs: BTreeSet::new(),
        aliases: BTreeMap::new(),
        callbacks: BTreeMap::new(),
        enums: BTreeSet::new(),
        layouts: BTreeMap::new(),
    };
    for api in &apis {
        for s in api["structs"].as_array().unwrap() {
            cx.structs.insert(s["name"].as_str().unwrap().to_string());
        }
        for a in api["aliases"].as_array().into_iter().flatten() {
            let name = a["name"].as_str().unwrap();
            if !RENAMES.iter().any(|(from, _)| *from == name) && name != "Quaternion" {
                cx.aliases.insert(name.to_string(), a["type"].as_str().unwrap().to_string());
            }
        }
        for c in api["callbacks"].as_array().into_iter().flatten() {
            let params = c["params"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| p["type"].as_str().unwrap().to_string());
            cx.callbacks.insert(
                c["name"].as_str().unwrap().to_string(),
                (c["returnType"].as_str().unwrap().to_string(), params.collect()),
            );
        }
        for e in api["enums"].as_array().unwrap() {
            cx.enums.insert(e["name"].as_str().unwrap().to_string());
        }
    }
    // `Quaternion` is a struct of its own here, laid out as `Vector4`
    cx.structs.insert("Quaternion".to_string());

    // structs, in declaration order: a struct only holds the ones before it by value
    let mut structs = String::new();
    structs.push_str(HEADER);
    structs.push_str(
        "//\n\
         // raylib's structs, laid out as in C and described for `core::reflect`. `Texture2D` and `TextureCubemap` are `Texture`,\n\
         // `RenderTexture2D` is `RenderTexture` and `Camera` is `Camera3D`; `Quaternion` is a\n\
         // struct of its own with the layout of `Vector4`.\n",
    );
    let mut layouts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut struct_list: Vec<&Value> = Vec::new();
    for api in &apis {
        for s in api["structs"].as_array().unwrap() {
            let name = s["name"].as_str().unwrap();
            if !OPAQUE.contains(&name) && seen.insert(name.to_string()) {
                struct_list.push(s);
            }
        }
    }
    let vector4 = struct_list.iter().position(|s| s["name"] == "Vector4").unwrap();
    let mut quaternion = struct_list[vector4].clone();
    quaternion["name"] = Value::from("Quaternion");
    quaternion["description"] = Value::from(
        "Quaternion, a rotation: x, y and z times the sine of half the angle, w its cosine",
    );
    struct_list.insert(vector4 + 1, &*Box::leak(Box::new(quaternion)));
    for s in struct_list {
        let name = s["name"].as_str().unwrap();
        let mut offset = 0;
        let mut align = 1;
        let mut info = StructInfo { name: name.to_string(), size: 0, align: 0, fields: Vec::new() };
        structs.push('\n');
        doc(&mut structs, "", s["description"].as_str());
        let _ = writeln!(structs, "#[copy]\n#[reflect]\npub struct {name} {{");
        for f in s["fields"].as_array().unwrap() {
            let cname = f["name"].as_str().unwrap();
            let ty = cx
                .ty(f["type"].as_str().unwrap())
                .unwrap_or_else(|why| panic!("{name}.{cname}: {why}"));
            let (size, a) = cx.size_align(&ty);
            offset = round_up(offset, a);
            align = align.max(a);
            let fname = snake(cname);
            doc(&mut structs, "    ", f["description"].as_str());
            let _ = writeln!(structs, "    pub {fname}: {},", ty.render());
            info.fields.push((fname, cname.to_string(), offset));
            offset += size;
        }
        structs.push_str("}\n");
        info.size = round_up(offset, align);
        info.align = align;
        cx.layouts.insert(name.to_string(), (info.size, align));
        layouts.push(info);
    }

    // functions
    let mut ffi = String::new();
    ffi.push_str(HEADER);
    ffi.push_str(
        "//\n\
         // raylib's and rlgl's C functions under their C names, for what the safe functions of\n\
         // the package do not cover. Calls go in `unchecked`. `char *` is `*u8` and a string\n\
         // must end in a NUL; enumerations are `i32`.\n\nextern \"C\" {\n",
    );
    let mut functions = BTreeSet::new();
    let mut skipped = Vec::new();
    let mut first = true;
    for (api, section) in apis.iter().zip(["raylib", "rlgl"]) {
        for f in api["functions"].as_array().unwrap() {
            let name = f["name"].as_str().unwrap();
            let mut params = Vec::new();
            let mut why = None;
            for p in f["params"].as_array().into_iter().flatten() {
                let ctype = p["type"].as_str().unwrap();
                if ctype == "..." {
                    params.push("...".to_string());
                    continue;
                }
                match cx.ty(ctype) {
                    Ok(Ty::Opaque) => {
                        why = Some(format!("takes a `{ctype}` by value, whose layout is not given"))
                    }
                    Ok(Ty::Array(inner, _)) => params.push(format!(
                        "{}: *{}",
                        snake(p["name"].as_str().unwrap()),
                        inner.render()
                    )),
                    Ok(ty) => params.push(format!(
                        "{}: {}",
                        snake(p["name"].as_str().unwrap()),
                        ty.render()
                    )),
                    Err(unsaid) => why = Some(format!("takes {unsaid}")),
                }
            }
            let ret = match cx.ty(f["returnType"].as_str().unwrap()) {
                Ok(Ty::Void) => String::new(),
                Ok(Ty::Opaque) => {
                    why = Some("returns a struct whose layout is not given".to_string());
                    String::new()
                }
                Ok(ty) => format!(" -> {}", ty.render()),
                Err(unsaid) => {
                    why = Some(format!("returns {unsaid}"));
                    String::new()
                }
            };
            if let Some(why) = why {
                skipped.push((name.to_string(), why));
                continue;
            }
            if first {
                let _ = writeln!(ffi, "    // {section}");
            } else if section == "rlgl" && name == "rlMatrixMode" {
                let _ = writeln!(ffi, "\n    // rlgl");
            }
            if !first {
                ffi.push('\n');
            }
            first = false;
            doc(&mut ffi, "    ", f["description"].as_str());
            let _ = writeln!(ffi, "    pub fn {name}({}){ret};", params.join(", "));
            functions.insert(name.to_string());
        }
    }
    ffi.push_str("}\n");
    if !skipped.is_empty() {
        ffi.push_str("\n// Not declared:\n");
        for (name, why) in &skipped {
            let _ = writeln!(ffi, "// - `{name}` {why}.");
        }
    }

    // enumerations and number defines
    let mut enums = String::new();
    enums.push_str(HEADER);
    enums.push_str(
        "//\n\
         // raylib's and rlgl's enumerations, and rlgl's number defines, as constants under their\n\
         // C names: `KEY_SPACE`, `FLAG_WINDOW_RESIZABLE`, `PIXELFORMAT_UNCOMPRESSED_R8G8B8A8`.\n\
         // Flags passed as `unsigned int` are `u32`; everything else is `i32`.\n",
    );
    let mut names = BTreeSet::new();
    for api in &apis {
        for e in api["enums"].as_array().unwrap() {
            let ename = e["name"].as_str().unwrap();
            let ty = if UNSIGNED_ENUMS.contains(&ename) { "u32" } else { "i32" };
            enums.push('\n');
            let _ =
                writeln!(enums, "// {ename}: {}", e["description"].as_str().unwrap_or("").trim());
            for v in e["values"].as_array().unwrap() {
                let vname = v["name"].as_str().unwrap();
                if !names.insert(vname.to_string()) {
                    continue;
                }
                doc(&mut enums, "", v["description"].as_str());
                let _ =
                    writeln!(enums, "pub const {vname}: {ty} = {};", v["value"].as_i64().unwrap());
            }
        }
    }
    // raylib's defines that give an enumeration's value another name
    let mut aliases = String::new();
    for d in apis[0]["defines"].as_array().unwrap() {
        let dname = d["name"].as_str().unwrap();
        let Some(target) = d["value"].as_str() else { continue };
        if d["type"].as_str() != Some("UNKNOWN") || names.contains(dname) || !names.contains(target)
        {
            continue;
        }
        names.insert(dname.to_string());
        let _ =
            writeln!(aliases, "/// The same as `{target}`.\npub const {dname}: i32 = {target};");
    }
    if !aliases.is_empty() {
        enums.push_str("\n// other names raylib gives some of these\n");
        enums.push_str(&aliases);
    }
    let mut defines = String::new();
    for api in &apis[1..] {
        for d in api["defines"].as_array().unwrap() {
            let dname = d["name"].as_str().unwrap();
            if !dname.starts_with("RL_") || names.contains(dname) {
                continue;
            }
            let value = match d["type"].as_str().unwrap() {
                "INT" => d["value"].as_i64().map(|v| v.to_string()),
                "HEX" => d["value"]
                    .as_str()
                    .and_then(|v| i64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                    .map(|v| v.to_string()),
                _ => None,
            };
            let Some(value) = value else { continue };
            names.insert(dname.to_string());
            doc(&mut defines, "", d["description"].as_str());
            let _ = writeln!(defines, "pub const {dname}: i32 = {value};");
        }
    }
    if !defines.is_empty() {
        enums.push_str("\n// rlgl's defines\n");
        enums.push_str(&defines);
    }

    Bindings { ffi, structs, enums, layouts, functions, skipped }
}
