//! Structs passed to and returned from C by value.
//!
//! Every shape is checked against a real C compiler: the test generates a C file whose
//! functions verify what they receive, and an Ebe program that calls them and verifies what
//! comes back. Each leaf of each struct gets a distinct value so a swapped or shifted field
//! cannot go unnoticed.

mod common;

use common::{Workspace, run_workspace};

#[derive(Clone)]
enum Ty {
    U8,
    I32,
    U32,
    I64,
    F32,
    F64,
    Ptr,
    Struct(&'static str),
    Array(Box<Ty>, usize),
}

struct Def {
    name: &'static str,
    fields: Vec<(&'static str, Ty)>,
}

fn arr(ty: Ty, n: usize) -> Ty {
    Ty::Array(Box::new(ty), n)
}

fn defs() -> Vec<Def> {
    use Ty::*;
    let def = |name, fields: &[(&'static str, Ty)]| Def { name, fields: fields.to_vec() };
    vec![
        // four bytes in one integer register
        def("Color", &[("r", U8), ("g", U8), ("b", U8), ("a", U8)]),
        // homogeneous float aggregates
        def("V2", &[("x", F32), ("y", F32)]),
        def("V3", &[("x", F32), ("y", F32), ("z", F32)]),
        def("Rect", &[("x", F32), ("y", F32), ("w", F32), ("h", F32)]),
        def("D2", &[("x", F64), ("y", F64)]),
        def("D4", &[("a", F64), ("b", F64), ("c", F64), ("d", F64)]),
        // an integer and a float sharing eight bytes
        def("IntFloat", &[("i", I32), ("f", F32)]),
        def("FloatInt", &[("f", F32), ("i", I32)]),
        // an integer eightbyte and a float eightbyte, both orders
        def("LongDouble", &[("l", I64), ("d", F64)]),
        def("DoubleLong", &[("d", F64), ("l", I64)]),
        def("FloatDouble", &[("f", F32), ("d", F64)]),
        def("LongLong", &[("a", I64), ("b", I64)]),
        // twelve bytes: the second register is only half used
        def("Int3", &[("a", I32), ("b", I32), ("c", I32)]),
        // larger than two registers
        def("Tex", &[("id", U32), ("w", I32), ("h", I32), ("mip", I32), ("fmt", I32)]),
        def("Img", &[("data", Ptr), ("w", I32), ("h", I32), ("mip", I32), ("fmt", I32)]),
        def(
            "Cam",
            &[("offset", Struct("V2")), ("target", Struct("V2")), ("rot", F32), ("zoom", F32)],
        ),
        def("Big", &[("a", I64), ("b", F64), ("c", I64), ("d", F64), ("e", I64)]),
        // nested structs and arrays
        def("Line", &[("a", Struct("V2")), ("b", Struct("V2"))]),
        def("Mat2", &[("m", arr(F32, 4))]),
        def("Bytes3", &[("b", arr(U8, 3))]),
        def("Bytes7", &[("b", arr(U8, 7))]),
        def("Bytes9", &[("b", arr(U8, 9))]),
        def("Padded", &[("i", I32), ("c", U8)]),
        def("Tagged", &[("tag", U8), ("at", Struct("V2"))]),
        def("OneFloat", &[("f", F32)]),
        def("OneLong", &[("l", I64)]),
        def("Handle", &[("p", Ptr), ("len", U32)]),
    ]
}

fn find<'a>(defs: &'a [Def], name: &str) -> &'a Def {
    defs.iter().find(|d| d.name == name).unwrap()
}

fn c_decl(ty: &Ty, name: &str) -> String {
    match ty {
        Ty::U8 => format!("uint8_t {name}"),
        Ty::I32 => format!("int32_t {name}"),
        Ty::U32 => format!("uint32_t {name}"),
        Ty::I64 => format!("int64_t {name}"),
        Ty::F32 => format!("float {name}"),
        Ty::F64 => format!("double {name}"),
        Ty::Ptr => format!("char *{name}"),
        Ty::Struct(s) => format!("{s} {name}"),
        Ty::Array(elem, n) => c_decl(elem, &format!("{name}[{n}]")),
    }
}

fn ebe_type(ty: &Ty) -> String {
    match ty {
        Ty::U8 => "u8".into(),
        Ty::I32 => "i32".into(),
        Ty::U32 => "u32".into(),
        Ty::I64 => "i64".into(),
        Ty::F32 => "f32".into(),
        Ty::F64 => "f64".into(),
        Ty::Ptr => "*u8".into(),
        Ty::Struct(s) => s.to_string(),
        Ty::Array(elem, n) => format!("[{}; {n}]", ebe_type(elem)),
    }
}

/// C paths of the scalars inside a value, in declaration order.
fn leaves(defs: &[Def], ty: &Ty, path: String, out: &mut Vec<(String, Ty)>) {
    match ty {
        Ty::Struct(s) => {
            for (name, fty) in &find(defs, s).fields {
                leaves(defs, fty, format!("{path}.{name}"), out);
            }
        }
        Ty::Array(elem, n) => {
            for i in 0..*n {
                leaves(defs, elem, format!("{path}[{i}]"), out);
            }
        }
        _ => out.push((path, ty.clone())),
    }
}

/// Value of the `k`th scalar (counted from 1), plus `delta`.
fn c_value(ty: &Ty, k: u32, delta: u32) -> String {
    let int = k * 3 + 1 + delta;
    match ty {
        Ty::F32 => format!("{}.5f", k + delta),
        Ty::F64 => format!("{}.25", k + delta),
        Ty::Ptr => format!("(char *){}", 4096 + int),
        Ty::I64 => format!("{}LL", 1_000_000_000_000 + int as u64),
        _ => int.to_string(),
    }
}

fn ebe_literal(defs: &[Def], ty: &Ty, k: &mut u32, delta: u32) -> String {
    match ty {
        Ty::Struct(s) => {
            let fields: Vec<String> = find(defs, s)
                .fields
                .iter()
                .map(|(name, fty)| format!("{name}: {}", ebe_literal(defs, fty, k, delta)))
                .collect();
            format!("{s} {{ {} }}", fields.join(", "))
        }
        Ty::Array(elem, n) => {
            let items: Vec<String> = (0..*n).map(|_| ebe_literal(defs, elem, k, delta)).collect();
            format!("[{}]", items.join(", "))
        }
        _ => {
            *k += 1;
            let int = *k * 3 + 1 + delta;
            match ty {
                Ty::F32 => format!("{}.5f32", *k + delta),
                Ty::F64 => format!("{}.25f64", *k + delta),
                Ty::Ptr => format!("({}usize as *u8)", 4096 + int),
                Ty::I64 => format!("{}i64", 1_000_000_000_000 + int as u64),
                _ => format!("{int}{}", ebe_type(ty)),
            }
        }
    }
}

fn literal(defs: &[Def], name: &'static str, delta: u32) -> String {
    ebe_literal(defs, &Ty::Struct(name), &mut 0, delta)
}

/// The C expression that is true when `var` holds the value `literal(name, delta)` builds.
fn c_matches(defs: &[Def], name: &'static str, var: &str, delta: u32) -> String {
    let mut all = Vec::new();
    leaves(defs, &Ty::Struct(name), var.to_string(), &mut all);
    let checks: Vec<String> = all
        .iter()
        .enumerate()
        .map(|(i, (path, ty))| format!("{path} == {}", c_value(ty, i as u32 + 1, delta)))
        .collect();
    checks.join(" && ")
}

/// Hand-written cases for where a struct lands after other arguments used up registers.
/// `{name}` in the C text stands for "the argument holds its expected value".
struct Placement {
    name: &'static str,
    /// C parameter list.
    c_params: &'static str,
    /// C condition; struct parameters are checked with `OK(Type, var)`.
    c_check: &'static str,
    /// Ebe parameter list.
    ebe_params: &'static str,
    /// Ebe arguments; `LIT(Type)` stands for the struct's expected value.
    ebe_args: &'static str,
}

const PLACEMENTS: &[Placement] = &[
    Placement {
        name: "rect_after_eight_floats",
        c_params: "float a, float b, float c, float d, float e, float f, float g, float h, Rect r, float t",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7 && h == 8 && OK(Rect, r) && t == 9",
        ebe_params: "a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32, r: Rect, t: f32",
        ebe_args: "1.0f32, 2.0f32, 3.0f32, 4.0f32, 5.0f32, 6.0f32, 7.0f32, 8.0f32, LIT(Rect), 9.0f32",
    },
    Placement {
        // the three floats do not fit in the two registers left: all of them go to the stack
        name: "vec3_after_six_floats",
        c_params: "float a, float b, float c, float d, float e, float f, V3 v, float t, float u",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && OK(V3, v) && t == 9 && u == 10",
        ebe_params: "a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, v: V3, t: f32, u: f32",
        ebe_args: "1.0f32, 2.0f32, 3.0f32, 4.0f32, 5.0f32, 6.0f32, LIT(V3), 9.0f32, 10.0f32",
    },
    Placement {
        name: "two_registers_after_seven_longs",
        c_params: "int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, LongDouble s, int64_t t",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7 && OK(LongDouble, s) && t == 9",
        ebe_params: "a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, s: LongDouble, t: i64",
        ebe_args: "1i64, 2i64, 3i64, 4i64, 5i64, 6i64, 7i64, LIT(LongDouble), 9i64",
    },
    Placement {
        name: "mixed_after_six_longs",
        c_params: "int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, LongDouble s, int64_t t, double u",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && OK(LongDouble, s) && t == 9 && u == 10",
        ebe_params: "a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, s: LongDouble, t: i64, u: f64",
        ebe_args: "1i64, 2i64, 3i64, 4i64, 5i64, 6i64, LIT(LongDouble), 9i64, 10.0",
    },
    Placement {
        name: "rect_after_seven_doubles",
        c_params: "double a, double b, double c, double d, double e, double f, double g, Rect r, float t",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7 && OK(Rect, r) && t == 9",
        ebe_params: "a: f64, b: f64, c: f64, d: f64, e: f64, f: f64, g: f64, r: Rect, t: f32",
        ebe_args: "1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, LIT(Rect), 9.0f32",
    },
    Placement {
        name: "two_longs_after_five_longs",
        c_params: "int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, LongLong s, int64_t t",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && OK(LongLong, s) && t == 9",
        ebe_params: "a: i64, b: i64, c: i64, d: i64, e: i64, s: LongLong, t: i64",
        ebe_args: "1i64, 2i64, 3i64, 4i64, 5i64, LIT(LongLong), 9i64",
    },
    Placement {
        // a small struct on the stack next to narrow integers
        name: "color_after_nine_ints",
        c_params: "int a, int b, int c, int d, int e, int f, int g, int h, int x, Color col, int y, Color col2, uint8_t z",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7 && h == 8 && x == 9 && OK(Color, col) && y == 10 && OK(Color, col2) && z == 11",
        ebe_params: "a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, x: i32, col: Color, y: i32, col2: Color, z: u8",
        ebe_args: "1, 2, 3, 4, 5, 6, 7, 8, 9, LIT(Color), 10, LIT(Color), 11u8",
    },
    Placement {
        // floats and a float struct packed on the stack
        name: "vec2_after_nine_floats",
        c_params: "float a, float b, float c, float d, float e, float f, float g, float h, float x, V2 v, float y, V3 w, double z",
        c_check: "a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7 && h == 8 && x == 9 && OK(V2, v) && y == 10 && OK(V3, w) && z == 11",
        ebe_params: "a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32, x: f32, v: V2, y: f32, w: V3, z: f64",
        ebe_args: "1.0f32, 2.0f32, 3.0f32, 4.0f32, 5.0f32, 6.0f32, 7.0f32, 8.0f32, 9.0f32, LIT(V2), 10.0f32, LIT(V3), 11.0",
    },
    Placement {
        name: "two_rects",
        c_params: "Rect a, Rect b",
        c_check: "OK(Rect, a) && OK(Rect, b)",
        ebe_params: "a: Rect, b: Rect",
        ebe_args: "LIT(Rect), LIT(Rect)",
    },
    Placement {
        // the shape of raylib's DrawTexturePro
        name: "texture_pro",
        c_params: "Tex tex, Rect source, Rect dest, V2 origin, float rotation, Color tint",
        c_check: "OK(Tex, tex) && OK(Rect, source) && OK(Rect, dest) && OK(V2, origin) && rotation == 9 && OK(Color, tint)",
        ebe_params: "tex: Tex, source: Rect, dest: Rect, origin: V2, rotation: f32, tint: Color",
        ebe_args: "LIT(Tex), LIT(Rect), LIT(Rect), LIT(V2), 9.0f32, LIT(Color)",
    },
    Placement {
        // the shape of raylib's DrawTriangle3D
        name: "triangle",
        c_params: "V3 a, V3 b, V3 c, Color color",
        c_check: "OK(V3, a) && OK(V3, b) && OK(V3, c) && OK(Color, color)",
        ebe_params: "a: V3, b: V3, c: V3, color: Color",
        ebe_args: "LIT(V3), LIT(V3), LIT(V3), LIT(Color)",
    },
    Placement {
        name: "many_large",
        c_params: "Cam cam, int a, Img img, Big big, Bytes9 bytes, double d, Tex tex",
        c_check: "OK(Cam, cam) && a == 1 && OK(Img, img) && OK(Big, big) && OK(Bytes9, bytes) && d == 2 && OK(Tex, tex)",
        ebe_params: "cam: Cam, a: i32, img: Img, big: Big, bytes: Bytes9, d: f64, tex: Tex",
        ebe_args: "LIT(Cam), 1, LIT(Img), LIT(Big), LIT(Bytes9), 2.0, LIT(Tex)",
    },
    Placement {
        name: "everything_small",
        c_params: "Color c, V2 v, IntFloat i, Padded p, Bytes3 b3, Bytes7 b7, OneFloat f, OneLong l, Handle h, Tagged t",
        c_check: "OK(Color, c) && OK(V2, v) && OK(IntFloat, i) && OK(Padded, p) && OK(Bytes3, b3) && OK(Bytes7, b7) && OK(OneFloat, f) && OK(OneLong, l) && OK(Handle, h) && OK(Tagged, t)",
        ebe_params: "c: Color, v: V2, i: IntFloat, p: Padded, b3: Bytes3, b7: Bytes7, f: OneFloat, l: OneLong, h: Handle, t: Tagged",
        ebe_args: "LIT(Color), LIT(V2), LIT(IntFloat), LIT(Padded), LIT(Bytes3), LIT(Bytes7), LIT(OneFloat), LIT(OneLong), LIT(Handle), LIT(Tagged)",
    },
];

/// Replace `MACRO(Type` ... `)` occurrences using `f(type, rest_of_arguments)`.
fn expand(
    text: &str,
    macro_name: &str,
    defs: &[Def],
    f: impl Fn(&'static str, &str) -> String,
) -> String {
    let mut out = String::new();
    let mut rest = text;
    let open = format!("{macro_name}(");
    while let Some(start) = rest.find(&open) {
        out.push_str(&rest[..start]);
        let after = &rest[start + open.len()..];
        let end = after.find(')').unwrap();
        let mut parts = after[..end].splitn(2, ',');
        let ty = parts.next().unwrap().trim();
        let arg = parts.next().unwrap_or("").trim();
        out.push_str(&f(find(defs, ty).name, arg));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn c_source(defs: &[Def]) -> String {
    let mut c = String::from("#include <stdint.h>\n#include <stdbool.h>\n#include <string.h>\n\n");
    for def in defs {
        let fields: Vec<String> =
            def.fields.iter().map(|(n, t)| format!("{};", c_decl(t, n))).collect();
        c.push_str(&format!("typedef struct {{ {} }} {};\n", fields.join(" "), def.name));
    }
    for def in defs {
        let name = def.name;
        let mut all = Vec::new();
        leaves(defs, &Ty::Struct(name), "v".to_string(), &mut all);
        let set: Vec<String> = all
            .iter()
            .enumerate()
            .map(|(i, (path, ty))| format!("{path} = {};", c_value(ty, i as u32 + 1, 0)))
            .collect();
        let inc: Vec<String> = all.iter().map(|(path, _)| format!("{path} += 1;")).collect();
        c.push_str(&format!(
            "\n{name} ret_{name}(void) {{ {name} v; memset(&v, 0, sizeof v); {} return v; }}\n",
            set.join(" ")
        ));
        c.push_str(&format!(
            "int take_{name}(int before, {name} v, int after) {{ return before == 11 && after == 22 && {}; }}\n",
            c_matches(defs, name, "v", 0)
        ));
        c.push_str(&format!("{name} inc_{name}({name} v) {{ {} return v; }}\n", inc.join(" ")));
        // a large result together with arguments: the result pointer must not shift them
        c.push_str(&format!(
            "{name} pick_{name}(int64_t a, {name} v, int64_t b) {{ if (a != 5 || b != 6) memset(&v, 0, sizeof v); return v; }}\n"
        ));
        // C is free to scribble over its own copy
        c.push_str(&format!(
            "int clobber_{name}({name} v) {{ int ok = {}; memset(&v, 0xAA, sizeof v); return ok; }}\n",
            c_matches(defs, name, "v", 0)
        ));
    }
    for p in PLACEMENTS {
        let check =
            expand(p.c_check, "OK", defs, |ty, var| format!("({})", c_matches(defs, ty, var, 0)));
        c.push_str(&format!("\nbool place_{}({}) {{ return {check}; }}\n", p.name, p.c_params));
    }
    c
}

fn ebe_source(defs: &[Def]) -> String {
    let mut e = String::new();
    for def in defs {
        let fields: Vec<String> =
            def.fields.iter().map(|(n, t)| format!("{n}: {}", ebe_type(t))).collect();
        e.push_str(&format!("#[copy]\nstruct {} {{ {} }}\n", def.name, fields.join(", ")));
    }
    e.push_str("\nextern \"C\" {\n");
    for def in defs {
        let n = def.name;
        e.push_str(&format!("    fn ret_{n}() -> {n};\n"));
        e.push_str(&format!("    fn take_{n}(before: i32, v: {n}, after: i32) -> i32;\n"));
        e.push_str(&format!("    fn inc_{n}(v: {n}) -> {n};\n"));
        e.push_str(&format!("    fn pick_{n}(a: i64, v: {n}, b: i64) -> {n};\n"));
        e.push_str(&format!("    fn clobber_{n}(v: {n}) -> i32;\n"));
    }
    for p in PLACEMENTS {
        e.push_str(&format!("    fn place_{}({}) -> bool;\n", p.name, p.ebe_params));
    }
    e.push_str("}\n\n");
    e.push_str(
        "fn check(name: str, ok: bool) {\n    if !ok { println(\"FAIL {}\", name); }\n}\n\n",
    );
    e.push_str("struct Holder { before: i64, rect: Rect, tex: Tex, color: Color, after: i64 }\n\n");

    for def in defs {
        let n = def.name;
        let lit = literal(defs, n, 0);
        let lit1 = literal(defs, n, 1);
        e.push_str(&format!("fn test_{n}() {{\n"));
        e.push_str(&format!("    check(\"ret {n}\", unchecked {{ ret_{n}() }} == {lit});\n"));
        e.push_str(&format!(
            "    check(\"take {n}\", unchecked {{ take_{n}(11, {lit}, 22) }} == 1);\n"
        ));
        e.push_str(&format!("    check(\"inc {n}\", unchecked {{ inc_{n}({lit}) }} == {lit1});\n"));
        e.push_str(&format!(
            "    check(\"pick {n}\", unchecked {{ pick_{n}(5i64, {lit}, 6i64) }} == {lit});\n"
        ));
        // the caller's value survives whatever C does to its copy
        e.push_str(&format!("    let mut kept = {lit};\n"));
        e.push_str(&format!(
            "    check(\"clobber {n}\", unchecked {{ clobber_{n}(kept) }} == 1 && kept == {lit});\n"
        ));
        // through a reference, a raw pointer and an array element; into the same variable
        e.push_str("    let by_ref = &kept;\n");
        e.push_str(&format!(
            "    check(\"deref {n}\", unchecked {{ take_{n}(11, *by_ref, 22) }} == 1);\n"
        ));
        e.push_str(&format!("    let items = [{lit1}, {lit}];\n"));
        e.push_str(&format!(
            "    check(\"index {n}\", unchecked {{ take_{n}(11, items[1], 22) }} == 1);\n"
        ));
        e.push_str(&format!("    kept = unchecked {{ inc_{n}(kept) }};\n"));
        e.push_str(&format!("    check(\"in place {n}\", kept == {lit1});\n"));
        e.push_str(&format!("    unchecked {{ ret_{n}(); }}\n"));
        e.push_str("}\n\n");
    }

    e.push_str("fn test_placement() {\n");
    for p in PLACEMENTS {
        let args = expand(p.ebe_args, "LIT", defs, |ty, _| literal(defs, ty, 0));
        e.push_str(&format!(
            "    check(\"place {0}\", unchecked {{ place_{0}({args}) }});\n",
            p.name
        ));
    }
    e.push_str("}\n\n");

    // results written into the middle of a struct must not touch its neighbours
    e.push_str("fn test_fields() {\n");
    e.push_str(&format!(
        "    let mut h = Holder {{ before: 7i64, rect: {}, tex: {}, color: {}, after: 9i64 }};\n",
        literal(defs, "Rect", 1),
        literal(defs, "Tex", 1),
        literal(defs, "Color", 1)
    ));
    e.push_str("    unchecked {\n        h.rect = ret_Rect();\n        h.tex = ret_Tex();\n        h.color = ret_Color();\n    }\n");
    e.push_str(&format!(
        "    check(\"fields\", h.before == 7i64 && h.after == 9i64 && h.rect == {} && h.tex == {} && h.color == {});\n",
        literal(defs, "Rect", 0),
        literal(defs, "Tex", 0),
        literal(defs, "Color", 0)
    ));
    e.push_str("    unchecked {\n        check(\"field args\", take_Rect(11, h.rect, 22) == 1 && take_Tex(11, h.tex, 22) == 1 && take_Color(11, h.color, 22) == 1);\n    }\n");
    e.push_str("}\n\n");

    // many calls in one function: the copies made for C share their stack space
    e.push_str("fn test_many_calls() -> i32 {\n    let mut passed = 0;\n    unchecked {\n");
    for _ in 0..150 {
        e.push_str(&format!(
            "        passed += take_Tex(11, {}, 22) + take_Cam(11, {}, 22);\n",
            literal(defs, "Tex", 0),
            literal(defs, "Cam", 0)
        ));
    }
    e.push_str("    }\n    passed\n}\n\n");

    e.push_str("fn main() {\n");
    for def in defs {
        e.push_str(&format!("    test_{}();\n", def.name));
    }
    e.push_str("    test_placement();\n    test_fields();\n");
    e.push_str("    check(\"many calls\", test_many_calls() == 300);\n");
    e.push_str("    println(\"done\");\n}\n");
    e
}

#[test]
fn structs_cross_the_c_boundary_by_value() {
    let defs = defs();
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/abi.c\"]\n",
        &[("src/main.ebe", &ebe_source(&defs)), ("native/abi.c", &c_source(&defs))],
    );
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, "done\n", "stderr: {}", out.stderr);
    assert_eq!(out.code, 0);
}

/// C arguments for a placement: the Ebe arguments with C's literal suffixes and with
/// `LIT(Type)` built by the C side's `ret_Type()`.
fn c_args(p: &Placement) -> String {
    let mut out = String::new();
    let mut rest = p.ebe_args;
    while let Some(start) = rest.find("LIT(") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let end = after.find(')').unwrap();
        out.push_str(&format!("ret_{}()", &after[..end]));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out.replace("f32", "f").replace("i64", "").replace("u8", "")
}

/// The names of an Ebe parameter list.
fn param_names(params: &str) -> String {
    params.split(", ").map(|p| p.split(':').next().unwrap().trim()).collect::<Vec<_>>().join(", ")
}

fn c_callback_source(defs: &[Def]) -> String {
    let mut c = c_source(defs);
    c.push_str("\n#define UNUSED(x) (void)(x)\n");
    for def in defs {
        let n = def.name;
        let ok = c_matches(defs, n, "v", 0);
        c.push_str(&format!(
            "\ntypedef int (*take_fn_{n})(int, {n}, int);\n\
             typedef {n} (*ret_fn_{n})(int64_t, int64_t);\n\
             typedef {n} (*pick_fn_{n})(int64_t, {n}, int64_t);\n\
             int call_take_{n}(take_fn_{n} f) {{ return f(11, ret_{n}(), 22); }}\n\
             int call_ret_{n}(ret_fn_{n} f) {{ {n} v = f(5, 6); return {ok}; }}\n\
             int call_pick_{n}(pick_fn_{n} f) {{ {n} v = f(5, ret_{n}(), 6); return {ok}; }}\n\
             take_fn_{n} c_take_{n}(void) {{ return take_{n}; }}\n"
        ));
    }
    for p in PLACEMENTS {
        c.push_str(&format!(
            "\nbool call_place_{0}(bool (*f)({1})) {{ return f({2}); }}\n",
            p.name,
            p.c_params,
            c_args(p)
        ));
    }
    let ok = c_matches(defs, "Rect", "r", 0);
    c.push_str(&format!(
        "\ntypedef struct {{ int (*take)(int, Rect, int); Rect (*ret)(int64_t, int64_t); }} CHooks;\n\
         int call_hooks(const CHooks *h) {{ Rect r = h->ret(5, 6); return h->take(11, ret_Rect(), 22) && {ok}; }}\n"
    ));
    c
}

fn ebe_callback_source(defs: &[Def]) -> String {
    let mut e = String::new();
    for def in defs {
        let fields: Vec<String> =
            def.fields.iter().map(|(n, t)| format!("{n}: {}", ebe_type(t))).collect();
        e.push_str(&format!("#[copy]\nstruct {} {{ {} }}\n", def.name, fields.join(", ")));
    }
    e.push_str("\nstruct CHooks { take: fn(i32, Rect, i32) -> i32, ret: fn(i64, i64) -> Rect }\n");
    e.push_str("\nextern \"C\" {\n");
    for def in defs {
        let n = def.name;
        e.push_str(&format!("    fn ret_{n}() -> {n};\n"));
        e.push_str(&format!("    fn take_{n}(before: i32, v: {n}, after: i32) -> i32;\n"));
        e.push_str(&format!("    fn inc_{n}(v: {n}) -> {n};\n"));
        e.push_str(&format!("    fn call_take_{n}(f: fn(i32, {n}, i32) -> i32) -> i32;\n"));
        e.push_str(&format!("    fn call_ret_{n}(f: fn(i64, i64) -> {n}) -> i32;\n"));
        e.push_str(&format!("    fn call_pick_{n}(f: fn(i64, {n}, i64) -> {n}) -> i32;\n"));
        e.push_str(&format!("    fn c_take_{n}() -> fn(i32, {n}, i32) -> i32;\n"));
    }
    for p in PLACEMENTS {
        e.push_str(&format!("    fn place_{}({}) -> bool;\n", p.name, p.ebe_params));
        e.push_str(&format!(
            "    fn call_place_{0}(f: fn({1}) -> bool) -> bool;\n",
            p.name,
            ebe_param_types(p.ebe_params)
        ));
    }
    e.push_str("    fn call_hooks(h: &CHooks) -> i32;\n");
    e.push_str("}\n\n");
    e.push_str(
        "fn check(name: str, ok: bool) {\n    if !ok { println(\"FAIL {}\", name); }\n}\n\n",
    );

    for def in defs {
        let n = def.name;
        let lit = literal(defs, n, 0);
        let lit1 = literal(defs, n, 1);
        e.push_str(&format!(
            "fn cb_take_{n}(before: i32, v: {n}, after: i32) -> i32 {{\n    if before == 11 && after == 22 && v == ({lit}) {{ 1 }} else {{ 0 }}\n}}\n\n"
        ));
        e.push_str(&format!(
            "fn cb_ret_{n}(a: i64, b: i64) -> {n} {{\n    if a == 5i64 && b == 6i64 {{ {lit} }} else {{ {lit1} }}\n}}\n\n"
        ));
        e.push_str(&format!(
            "fn cb_pick_{n}(a: i64, v: {n}, b: i64) -> {n} {{\n    if a == 5i64 && b == 6i64 {{ v }} else {{ {lit1} }}\n}}\n\n"
        ));
        e.push_str(&format!("fn test_{n}() {{\n"));
        e.push_str(&format!(
            "    check(\"C calls take {n}\", unchecked {{ call_take_{n}(cb_take_{n}) }} == 1);\n"
        ));
        e.push_str(&format!(
            "    check(\"C calls ret {n}\", unchecked {{ call_ret_{n}(cb_ret_{n}) }} == 1);\n"
        ));
        e.push_str(&format!(
            "    check(\"C calls pick {n}\", unchecked {{ call_pick_{n}(cb_pick_{n}) }} == 1);\n"
        ));
        // Ebe calls through pointers of C-shaped types: to its own functions and to C's
        e.push_str(&format!("    let take: fn(i32, {n}, i32) -> i32 = cb_take_{n};\n"));
        e.push_str(&format!("    check(\"pointer take {n}\", take(11, {lit}, 22) == 1);\n"));
        e.push_str(&format!("    let ret: fn(i64, i64) -> {n} = cb_ret_{n};\n"));
        e.push_str(&format!("    check(\"pointer ret {n}\", ret(5i64, 6i64) == {lit});\n"));
        e.push_str(&format!("    let pick: fn(i64, {n}, i64) -> {n} = cb_pick_{n};\n"));
        e.push_str(&format!(
            "    check(\"pointer pick {n}\", pick(5i64, {lit}, 6i64) == {lit});\n"
        ));
        e.push_str(&format!("    let from_c = unchecked {{ c_take_{n}() }};\n"));
        e.push_str(&format!(
            "    check(\"C pointer take {n}\", unchecked {{ from_c(11, {lit}, 22) }} == 1);\n"
        ));
        e.push_str(&format!("    let inc = unchecked {{ inc_{n} }};\n"));
        e.push_str(&format!(
            "    check(\"C function as a value {n}\", unchecked {{ inc({lit}) }} == {lit1});\n"
        ));
        e.push_str("}\n\n");
    }
    for p in PLACEMENTS {
        e.push_str(&format!(
            "fn cb_place_{0}({1}) -> bool {{\n    unchecked {{ place_{0}({2}) }}\n}}\n\n",
            p.name,
            p.ebe_params,
            param_names(p.ebe_params)
        ));
    }
    e.push_str("fn test_placement() {\n");
    for p in PLACEMENTS {
        e.push_str(&format!(
            "    check(\"C calls place {0}\", unchecked {{ call_place_{0}(cb_place_{0}) }});\n",
            p.name
        ));
    }
    e.push_str("}\n\n");

    let rect = literal(defs, "Rect", 0);
    let rect1 = literal(defs, "Rect", 1);
    let v2 = literal(defs, "V2", 0);
    // generic code, closures, methods of `dyn` values and statics around C-shaped types
    e.push_str(&format!(
        r#"fn apply<T>(f: fn(T) -> T, v: T) -> T {{
    f(v)
}}

fn same(r: Rect) -> Rect {{
    r
}}

trait Area {{
    fn area(&self, scale: V2) -> f32;
}}

impl Area for Rect {{
    fn area(&self, scale: V2) -> f32 {{
        self.w * self.h * scale.x * scale.y
    }}
}}

fn first_rect() -> Rect {{
    {rect}
}}

static FIRST: Rect = first_rect();

fn test_around() {{
    let hooks = CHooks {{ take: cb_take_Rect, ret: cb_ret_Rect }};
    check("hooks", unchecked {{ call_hooks(&hooks) }} == 1);
    check("generic", apply(same, {rect}) == {rect});
    let inc = unchecked {{ inc_Rect }};
    check("generic C pointer", apply(inc, {rect}) == {rect1});
    let scale = |r: Rect, s: V2| r.w * s.x;
    check("closure", scale({rect}, {v2}) == {rect}.w * {v2}.x);
    let shape: &dyn Area = &{rect};
    check("dyn", shape.area({v2}) == {rect}.w * {rect}.h * {v2}.x * {v2}.y);
    check("static", FIRST == {rect});
    let same_again: fn(Rect) -> Rect = same;
    let held: fn(Rect) -> Rect = same;
    check("identity", same_again as *u8 == held as *u8);
}}

"#
    ));
    e.push_str("fn main() {\n");
    for def in defs {
        e.push_str(&format!("    test_{}();\n", def.name));
    }
    e.push_str("    test_placement();\n    test_around();\n    println(\"done\");\n}\n");
    e
}

/// The types of an Ebe parameter list.
fn ebe_param_types(params: &str) -> String {
    params.split(", ").map(|p| p.split(':').nth(1).unwrap().trim()).collect::<Vec<_>>().join(", ")
}

/// C calls Ebe functions that take and return structs by value, through pointers to them;
/// Ebe calls through pointers of the same types, to its own functions and to C's.
#[test]
fn c_calls_ebe_functions_that_pass_structs() {
    let defs = defs();
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/abi.c\"]\n",
        &[
            ("src/main.ebe", &ebe_callback_source(&defs)),
            ("native/abi.c", &c_callback_source(&defs)),
        ],
    );
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, "done\n", "stderr: {}", out.stderr);
    assert_eq!(out.code, 0);
}

/// The extra arguments of a C function declared with `...` arrive where `va_arg` looks for
/// them: in registers or on the stack, depending on the platform and on how many fixed
/// arguments came first.
#[test]
fn variadic_c_functions_get_their_extra_arguments() {
    let c = r#"
#include <stdarg.h>
#include <stdint.h>
#include <string.h>

/* `kinds` says what follows: i = int, u = unsigned, l = int64_t, p = pointer to "ok" */
int check(const char *kinds, ...) {
    va_list ap;
    va_start(ap, kinds);
    int n = 0;
    for (const char *k = kinds; *k; k++) {
        int good = 0;
        switch (*k) {
            case 'i': good = va_arg(ap, int) == -100 - n; break;
            case 'u': good = va_arg(ap, unsigned) == 4000000000u; break;
            case 'l': good = va_arg(ap, int64_t) == -5000000000LL - n; break;
            case 'p': good = strcmp(va_arg(ap, const char *), "ok") == 0; break;
        }
        if (!good) { va_end(ap); return -1 - n; }
        n++;
    }
    va_end(ap);
    return n;
}

/* nine fixed arguments: on every platform some of them are on the stack already */
int64_t after_nine(int a, int b, int c, int d, int e, int f, int g, int h, int i, ...) {
    va_list ap;
    va_start(ap, i);
    int64_t x = va_arg(ap, int64_t);
    int y = va_arg(ap, int);
    va_end(ap);
    return (a + b + c + d + e + f + g + h + i) * 1000000 + x * 10 + y;
}
"#;
    let ebe = r#"
extern "C" {
    fn check(kinds: *u8, ...) -> i32;
    fn after_nine(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, i: i32, ...) -> i64;
    fn snprintf(buffer: *u8, size: usize, format: *u8, ...) -> i32;
}

fn main() {
    let big: u32 = 4000000000;
    let first: i32 = -100;
    unchecked {
        println("{}", check(c""));
        println("{}", check(c"i", first));
        println("{}", check(c"iliu", -100, -5000000001i64, -102, big));
        println("{}", check(c"pplipiuli", c"ok", c"ok", -5000000002i64, -103, c"ok", -105, big, -5000000007i64, -108));
        println("{}", after_nine(1, 2, 3, 4, 5, 6, 7, 8, 9, 12345i64, 6));
        let mut room: [u8; 64] = [0; 64];
        let n = snprintf(room.as_mut_slice().ptr(), 64, c"%d %s %lld", 7, c"seven", 77i64);
        println("{} {}", n, String::from_utf8_lossy(room.as_slice()[0..n as usize]));
    }
}
"#;
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/va.c\"]\n",
        &[("src/main.ebe", ebe), ("native/va.c", c)],
    );
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, "0\n1\n4\n9\n45123456\n10 7 seven 77\n", "stderr: {}", out.stderr);
}

#[test]
fn variadic_float_calls_promote_f32_to_f64() {
    let c = r#"
#include <stdarg.h>
double sum_doubles(int count, ...) {
    va_list args;
    va_start(args, count);
    double total = 0.0;
    for (int i = 0; i < count; i++) {
        total += va_arg(args, double);
    }
    va_end(args);
    return total;
}

double fixed_double(double value, ...) {
    return value;
}
"#;
    let ebe = r#"
extern "C" {
    fn sum_doubles(count: i32, ...) -> f64;
    fn fixed_double(value: f64, ...) -> f64;
    fn snprintf(buf: *u8, size: usize, format: *u8, ...) -> i32;
}

fn main() {
    let a: f32 = 1.5;
    let b: f64 = 2.25;
    let c: f32 = 0.75;
    let mut room: Vec<u8> = Vec::new();
    for _ in 0..64 {
        room.push(0);
    }
    unchecked {
        println("{} {}", sum_doubles(0), fixed_double(b));
        println("{}", sum_doubles(3, a, b, c));
        println("{}", sum_doubles(10, 1.0f64, 2.0f64, 3.0f64, 4.0f64, 5.0f64, 6.0f64, 7.0f64, 8.0f64, 9.0f64, 10.0f64));
        let n = snprintf(room.as_mut_slice().ptr(), 64, c"%.2f %.2f", a, b);
        println("{}", String::from_utf8_lossy(room.as_slice()[0..n as usize]));
    }
}
"#;
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/va_flt.c\"]\n",
        &[("src/main.ebe", ebe), ("native/va_flt.c", c)],
    );
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, "0.0 2.25\n4.5\n55.0\n1.50 2.25\n", "stderr: {}", out.stderr);
}

#[test]
fn what_a_variadic_declaration_allows() {
    let out = common::errors(
        r#"
extern "C" {
    fn printf(format: *u8, ...) -> i32;
    fn nothing_named(...) -> i32;
}

fn own(a: i32, ...) {}

fn main() {
    let small: u8 = 1;
    unchecked {
        printf(c"%d", small);
        printf(c"%f", 1.5);
        printf(c"%s", "text");
        printf();
    }
}
"#,
    );
    for needle in [
        "a C function that takes `...` names at least one parameter before it",
        "only a function of an `extern` block can take `...`",
        "`u8` is narrower than C's `int`: convert it with `as i32`",
        "`str` cannot be passed there",
        "`printf` takes at least 1 argument but 0 were supplied",
    ] {
        assert!(out.contains(needle), "expected `{needle}` in:\n{out}");
    }
}
