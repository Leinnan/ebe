//! Debug information: the object files of a program say which line of which file each
//! instruction comes from, and debuggers find the lines through them.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use common::Workspace;
use object::{Object, ObjectSection, ObjectSymbol};

const MAIN: &str = "\
fn square(x: i32) -> i32 {
    let y = x * x;
    y + 0
}

fn main() {
    let mut total = 0;
    for i in 0..4 {
        total += square(i);
    }
    println(\"{}\", total);
}
";

/// A DWARF section of an object file. In an ELF object the references between the sections
/// (into the strings, the line programs) are only in its relocations, so those are applied;
/// a Mach-O object has them in place.
fn dwarf_section<'a>(file: &object::File<'a>, id: gimli::SectionId) -> std::borrow::Cow<'a, [u8]> {
    // Mach-O names the sections `__debug_info`, ELF `.debug_info`
    let name = id.name();
    let Some(section) =
        file.section_by_name(name).or_else(|| file.section_by_name(&format!("__{}", &name[1..])))
    else {
        return Default::default();
    };
    let mut data = section.uncompressed_data().unwrap_or_default();
    if file.format() != object::BinaryFormat::Elf || file.kind() != object::ObjectKind::Relocatable
    {
        return data;
    }
    let bytes = data.to_mut();
    for (offset, relocation) in section.relocations() {
        if relocation.kind() != object::RelocationKind::Absolute || relocation.has_implicit_addend()
        {
            continue;
        }
        let base = match relocation.target() {
            object::RelocationTarget::Symbol(index) => {
                file.symbol_by_index(index).map_or(0, |s| s.address())
            }
            _ => 0,
        };
        let value = base.wrapping_add(relocation.addend() as u64);
        let at = offset as usize;
        match relocation.size() {
            32 => bytes[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes()),
            64 => bytes[at..at + 8].copy_from_slice(&value.to_le_bytes()),
            _ => {}
        }
    }
    data
}

/// The compile units of an object file: (name, the lines its line program covers, the files
/// those lines are in).
fn units(bytes: &[u8]) -> Vec<(String, BTreeSet<u64>, BTreeSet<String>)> {
    let file = object::File::parse(bytes).unwrap();
    let load = |id: gimli::SectionId| -> Result<std::borrow::Cow<'_, [u8]>, gimli::Error> {
        Ok(dwarf_section(&file, id))
    };
    let sections = gimli::DwarfSections::load(load).unwrap();
    let dwarf =
        sections.borrow(|section| gimli::EndianSlice::new(section, gimli::RunTimeEndian::Little));
    let mut out = Vec::new();
    let mut headers = dwarf.units();
    while let Some(header) = headers.next().unwrap() {
        let unit = dwarf.unit(header).unwrap();
        let name = unit.name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut lines = BTreeSet::new();
        let mut files = BTreeSet::new();
        if let Some(program) = unit.line_program.clone() {
            let mut rows = program.rows();
            while let Some((header, row)) = rows.next_row().unwrap() {
                if let Some(line) = row.line() {
                    lines.insert(line.get());
                }
                if let Some(file) = row.file(header) {
                    let name = dwarf.attr_string(&unit, file.path_name()).unwrap();
                    files.insert(name.to_string_lossy().into_owned());
                }
            }
        }
        out.push((name, lines, files));
    }
    out
}

/// The variables and parameters of each function the object describes: (function, variable,
/// the name of its type). Each must say where it is, except in the units `optimised` picks
/// by name: LLVM leaves out the location of a variable it optimised away.
fn variables(bytes: &[u8], optimised: fn(&str) -> bool) -> Vec<(String, String, String)> {
    let file = object::File::parse(bytes).unwrap();
    let load = |id: gimli::SectionId| -> Result<std::borrow::Cow<'_, [u8]>, gimli::Error> {
        Ok(dwarf_section(&file, id))
    };
    let sections = gimli::DwarfSections::load(load).unwrap();
    let dwarf =
        sections.borrow(|section| gimli::EndianSlice::new(section, gimli::RunTimeEndian::Little));
    let mut out = Vec::new();
    let mut headers = dwarf.units();
    while let Some(header) = headers.next().unwrap() {
        let unit = dwarf.unit(header).unwrap();
        let may_lack = optimised(&unit.name.map(|n| n.to_string_lossy()).unwrap_or_default());
        let name_of = |entry: &gimli::DebuggingInformationEntry<_>| -> String {
            entry
                .attr_value(gimli::DW_AT_name)
                .and_then(|v| dwarf.attr_string(&unit, v).ok())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let mut function = String::new();
        let mut entries = unit.entries();
        while let Some(entry) = entries.next_dfs().unwrap() {
            match entry.tag() {
                gimli::DW_TAG_subprogram => function = name_of(entry),
                gimli::DW_TAG_variable | gimli::DW_TAG_formal_parameter => {
                    assert!(may_lack || entry.attr(gimli::DW_AT_location).is_some());
                    let ty = match entry.attr_value(gimli::DW_AT_type) {
                        Some(gimli::AttributeValue::UnitRef(offset)) => {
                            name_of(&unit.entry(offset).unwrap())
                        }
                        _ => String::new(),
                    };
                    out.push((function.clone(), name_of(entry), ty));
                }
                _ => {}
            }
        }
    }
    out
}

fn objects(dir: &Path) -> Vec<Vec<u8>> {
    common::object_files(dir).into_iter().map(|(_, bytes)| bytes).collect()
}

#[test]
fn objects_say_which_line_each_instruction_comes_from() {
    if cfg!(windows) {
        return;
    }
    let ws = Workspace::single(MAIN);
    assert!(ws.engine().build().output.is_some());
    let mut found = false;
    for object in objects(&ws.objects()) {
        for (name, lines, files) in units(&object) {
            if name != "src/main.ebe" {
                continue;
            }
            found = true;
            // every line with code in it, of both functions
            for line in [1, 2, 3, 6, 7, 8, 9, 11] {
                assert!(lines.contains(&line), "no line {line} in {lines:?}");
            }
            let main = ws.path("src/main.ebe");
            assert!(files.iter().any(|f| Path::new(f) == main), "{files:?}");
            // the named locals, each with its type
            let vars = variables(&object, |_| false);
            for (function, name, ty) in
                [("square", "x", "i32"), ("square", "y", "i32"), ("main", "total", "i32")]
            {
                assert!(
                    vars.iter().any(|v| v.0 == function && v.1 == name && v.2 == ty),
                    "no {name}: {ty} in {function}: {vars:?}"
                );
            }
        }
    }
    assert!(found, "no compile unit for src/main.ebe");
}

/// The LLVM backend writes the same: lines and the named locals with their types.
#[cfg(feature = "llvm")]
#[test]
fn llvm_objects_describe_lines_and_locals() {
    if cfg!(windows) {
        return;
    }
    let ws = Workspace::single(MAIN);
    for profile in [ebe_engine::BuildProfile::Dev, ebe_engine::BuildProfile::Release] {
        let options = ebe_engine::BuildOptions {
            backend: ebe_engine::Backend::Llvm,
            profile,
            ..ebe_engine::BuildOptions::default()
        };
        let built = ws.engine().build_with(options);
        assert!(built.output.is_some(), "{}", common::render(&ws.root, &built));
        let dir =
            ws.own().join("obj").join("build-variants").join(options.profile_name()).join("llvm");
        let mut found = false;
        for object in objects(&dir) {
            for (name, lines, _) in units(&object) {
                if name == "src/main.ebe" {
                    found = true;
                    // a release build folds the loop, line 9, into a constant once core's
                    // range is inlined, and inlines `println`, whose call on line 11 is then
                    // named only as the inlined code's call site; `main` itself, line 6, stays
                    let line = if profile == ebe_engine::BuildProfile::Dev { 9 } else { 6 };
                    assert!(lines.contains(&line), "{profile:?}: {lines:?}");
                }
            }
            if profile == ebe_engine::BuildProfile::Dev {
                // core is optimised in a development build too
                let vars = variables(&object, |unit| unit != "src/main.ebe");
                if vars.iter().any(|v| v.0 == "square") {
                    assert!(
                        vars.iter().any(|v| v.0 == "square" && v.1 == "x" && v.2 == "i32"),
                        "{vars:?}"
                    );
                }
            }
        }
        assert!(found, "{profile:?}: no compile unit for src/main.ebe");
    }
}

/// lldb finds a line of the source in the program through the objects, as it would to stop
/// there. (Running the program under it needs the debugger to be allowed to, which a test
/// cannot ask for.)
#[cfg(target_os = "macos")]
#[test]
fn lldb_finds_the_lines() {
    let lldb = Path::new("/usr/bin/lldb");
    if !lldb.exists() {
        return;
    }
    let ws = Workspace::single(MAIN);
    let exe = ws.engine().build().output.unwrap();
    let out = Command::new(lldb)
        .args([
            "--batch",
            "-o",
            "breakpoint set --file main.ebe --line 2",
            "-o",
            "breakpoint set --name square",
        ])
        .arg(&exe)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("main.ebe:2"), "{text}");

    // a string that the first function uses must not come before the code in its object
    let ws = Workspace::single(
        "fn greet() {\n    println(\"hello\");\n}\n\nfn main() {\n    greet();\n}\n",
    );
    let exe = ws.engine().build().output.unwrap();
    let out = Command::new(lldb)
        .args(["--batch", "-o", "breakpoint set --name greet"])
        .arg(&exe)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("main.ebe:2"), "{text}");
}

/// gdb stops at a line, and the backtrace there names the functions and their lines.
#[cfg(target_os = "linux")]
#[test]
fn gdb_stops_at_a_line_and_shows_where() {
    if Command::new("gdb").arg("--version").output().is_err() {
        return;
    }
    let ws = Workspace::single(MAIN);
    let exe = ws.engine().build().output.unwrap();
    let out = Command::new("gdb")
        .args(["-batch", "-nx", "-ex", "break main.ebe:2", "-ex", "run", "-ex", "bt"])
        .arg(&exe)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("main.ebe:2"), "{text}");
    assert!(text.contains("square") && text.contains("main.ebe:9"), "{text}");
}

/// A panic in a development build lists the functions it happened in, innermost first;
/// `EBE_BACKTRACE=0` turns that off.
#[test]
fn a_panic_shows_where_it_happened() {
    let ws = Workspace::single(
        "fn inner(v: Vec<i32>) -> i32 {\n    v[5]\n}\n\nfn middle(n: i32) -> i32 {\n    let mut v = Vec::new();\n    v.push(n);\n    inner(v)\n}\n\nfn main() {\n    println(\"{}\", middle(3));\n}\n",
    );
    let exe = ws.engine().build().output.unwrap();
    let plain = Command::new(&exe).env("EBE_BACKTRACE", "0").output().unwrap();
    let plain = String::from_utf8_lossy(&plain.stderr);
    assert!(plain.contains("index out of bounds") && !plain.contains("backtrace"), "{plain}");
    let traced = Command::new(&exe).env_remove("EBE_BACKTRACE").output().unwrap();
    let traced = String::from_utf8_lossy(&traced.stderr);
    if cfg!(all(windows, not(target_arch = "x86_64"))) {
        assert!(traced.contains("no backtrace on Windows"), "{traced}");
        return;
    }
    let lines: Vec<&str> = traced.lines().collect();
    let at = |name: &str| lines.iter().position(|l| l.split_whitespace().nth(1) == Some(name));
    let (inner, middle, main) = (at("inner"), at("middle"), at("main"));
    assert!(inner.is_some() && inner < middle && middle < main, "{traced}");
    assert!(lines[inner.unwrap()].trim_start().starts_with("0:"), "{traced}");
}

/// The functions a panic lists are the ones on the stack, whichever back end made the
/// program. The call that panics is the last instruction of `inner` when LLVM lays it out,
/// so the address it would return to is the start of another function.
#[cfg(any(unix, all(windows, target_arch = "x86_64")))]
#[test]
fn a_panic_lists_the_same_functions_on_every_back_end() {
    use ebe_engine::{BuildOptions, BuildProfile};
    let ws = Workspace::single(
        "fn unrelated(x: i32) -> i32 { println(\"unrelated {}\", x); x + 1 }\n\
         fn inner(v: &Vec<i32>, i: usize) -> i32 { v[i] }\n\
         fn middle(v: &Vec<i32>) -> i32 { inner(v, 7) + 1 }\n\
         fn main() {\n    unrelated(1);\n    let v: Vec<i32> = Vec::new();\n    println(\"{}\", middle(&v));\n}\n",
    );
    let engine = ws.engine();
    let frames = |options: BuildOptions| -> Vec<String> {
        let exe = engine.build_with(options).output.unwrap();
        let out = Command::new(&exe).env("EBE_BACKTRACE", "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            text.contains("index out of bounds") && text.contains("stack backtrace:"),
            "{text}"
        );
        text.lines()
            .skip_while(|line| *line != "stack backtrace:")
            .skip(1)
            .filter_map(|line| {
                line.split_once(": ")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .map(str::to_string)
            })
            .collect()
    };
    let expected = ["inner", "middle", "main"];
    assert_eq!(frames(BuildOptions::default()), expected);
    // a release build inlines: it lists fewer functions, and none that is not a caller
    let inlined = |options: BuildOptions| {
        let listed = frames(BuildOptions { profile: BuildProfile::Release, ..options });
        assert!(listed.iter().all(|name| expected.contains(&name.as_str())), "{listed:?}");
        assert_eq!(listed.last().map(String::as_str), Some("main"), "{listed:?}");
    };
    inlined(BuildOptions::default());
    #[cfg(feature = "llvm")]
    {
        let llvm = BuildOptions { backend: ebe_engine::Backend::Llvm, ..BuildOptions::default() };
        assert_eq!(frames(llvm), expected);
        inlined(llvm);
    }
}

/// A function that asks to stay one stays in the backtrace of a build that inlines.
#[cfg(unix)]
#[test]
fn an_unoptimised_function_is_not_inlined() {
    use ebe_engine::{BuildOptions, BuildProfile};
    for attribute in ["#[optimize(none)]", "#[inline(never)]"] {
        let ws = Workspace::single(&format!(
            "{attribute}\nfn inner(v: &Vec<i32>, i: usize) -> i32 {{ v[i] }}\n\
             fn main() {{\n    let v: Vec<i32> = Vec::new();\n    println(\"{{}}\", inner(&v, 7));\n}}\n"
        ));
        let release = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
        let exe = ws.engine().build_with(release).output.unwrap();
        let out = Command::new(&exe).env("EBE_BACKTRACE", "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(text.contains(" inner"), "{attribute}: {text}");
    }
}

/// gdb shows the values of locals of every kind of type.
#[cfg(target_os = "linux")]
#[test]
fn gdb_shows_the_values_of_locals() {
    if Command::new("gdb").arg("--version").output().is_err() {
        return;
    }
    let ws = Workspace::single(
        "struct Point { x: i32, y: f64 }\nenum Shape { Dot, Rect { w: i32, h: i32 } }\nenum Color { Red, Green }\n\nfn show(p: Point, name: str, shape: Shape) -> i32 {\n    let total = p.x + 1;\n    let words = [1, 2, 3];\n    let color = Color::Green;\n    println(\"{} {} {}\", total, name, words[1]);\n    match shape {\n        Shape::Rect { w, h } => w * h + total + (color as i32),\n        _ => total,\n    }\n}\n\nfn main() {\n    println(\"{}\", show(Point { x: 41, y: 2.5 }, \"hello\", Shape::Rect { w: 3, h: 4 }));\n}\n",
    );
    let exe = ws.engine().build().output.unwrap();
    let out = Command::new("gdb")
        .args([
            "-batch",
            "-nx",
            "-ex",
            "break main.ebe:9",
            "-ex",
            "run",
            "-ex",
            "info args",
            "-ex",
            "info locals",
        ])
        .arg(&exe)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    for expected in [
        "p = {x = 41, y = 2.5}",
        "len = 5",
        "tag = 1",
        "Rect = {w = 3, h = 4}",
        "total = 42",
        "words = {1, 2, 3}",
        "color = Green",
    ] {
        assert!(text.contains(expected), "no `{expected}` in:\n{text}");
    }
}
