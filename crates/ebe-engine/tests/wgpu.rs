//! The wgpu package (`vendor/wgpu`): WebGPU through wgpu-native on the desktop and through
//! Dawn's emdawnwebgpu in the browser.
//!
//! The tests that build a program with the package are ignored: the first build compiles
//! wgpu from source with cargo, which takes a minute or two, and they need a graphics
//! adapter (a software one will do). Run them with a target directory that is kept:
//! `EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe-engine --test wgpu -- --ignored`.
//! The browser's side is tested in `crates/ebe/tests/web.rs`.

mod c_bindings;
mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use c_bindings::{Config, dump};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// wgpu-native's headers, which the desktop is built against.
const DESKTOP: &str = "vendor/wgpu/native/wgpu-native/ffi";
/// emdawnwebgpu's, which the browser is built against.
const WEB: &str = "vendor/wgpu/native/emdawnwebgpu/webgpu/include";

/// How WebGPU's C API becomes `vendor/wgpu`.
fn config() -> Config<'static> {
    Config {
        package: "wgpu",
        title: "wgpu-native 29.0.1.1 and emdawnwebgpu 20261202.174758",
        renames: &[("WGPU_", ""), ("WGPU", "")],
        // `SIZE_MAX` in C
        constant_types: &[("WGPU_STRLEN", "usize"), ("WGPU_WHOLE_MAP_SIZE", "usize")],
        test: "wgpu",
        screaming: true,
        also: "wgpu_web",
        typed_enums: true,
        portable_enums: &[(
            "WGPUPolygonMode",
            "Rasterization mode. WebGPU uses fill; line and point modes are native extensions.",
        )],
        init: true,
        ..Default::default()
    }
}

/// The two descriptions as one, and the names of what they declare differently.
fn merged() -> (String, Vec<String>) {
    c_bindings::merge(
        &read("vendor/wgpu/native/api/wgpu_api.json"),
        &read("vendor/wgpu/native/api/wgpu_web_api.json"),
    )
}

fn bindings() -> c_bindings::Bindings {
    // The Doxygen section exists only in the upstream docs.
    let api = merged().0.replace("[defaults]( SentinelValues)", "defaults");
    c_bindings::generate(&api, &config())
}

/// `src/sys/ffi.ebe` and `src/enums.ebe` are what the generator makes of the two API
/// descriptions. With `UPDATE_EXPECT` set, the files are rewritten instead.
#[test]
fn the_bindings_are_generated_from_the_api_descriptions() {
    let bindings = bindings();
    for (path, text) in [
        ("vendor/wgpu/src/sys/ffi.ebe", &bindings.ffi),
        ("vendor/wgpu/src/enums.ebe", &bindings.enums),
    ] {
        if std::env::var_os("UPDATE_EXPECT").is_some() {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            continue;
        }
        assert!(
            read(path) == *text,
            "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test wgpu`"
        );
    }
}

/// What the desktop's headers and the browser's both declare is the same in both, but for
/// these: where they differ, each side gets a declaration of its own under `#[cfg]`, and
/// the package's code has to say which it means. A version of either that changes the list
/// fails here, so that the difference is looked at.
#[test]
fn the_two_sets_of_headers_differ_where_they_are_known_to() {
    let (_, differing) = merged();
    // wgpu-native's take a count; Dawn's a maximum and a buffer the count is read from
    assert_eq!(
        differing,
        ["wgpuRenderPassEncoderMultiDrawIndirect", "wgpuRenderPassEncoderMultiDrawIndexedIndirect"]
    );
}

/// The functions a header declares: `WGPU_EXPORT` before them in `webgpu.h`, and nothing
/// but the indentation of an `extern "C"` block in wgpu-native's `wgpu.h`.
fn header_functions(path: &str) -> Vec<String> {
    let text = read(path);
    let mut out = Vec::new();
    for line in text.lines() {
        let rest = match line.strip_prefix("WGPU_EXPORT ") {
            Some(rest) => rest,
            None if path.ends_with("wgpu.h")
                && line.starts_with("    ")
                && line.ends_with(");") =>
            {
                line
            }
            None => continue,
        };
        let Some(open) = rest.find('(') else { continue };
        let name: String = rest[..open]
            .trim_end()
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let name: String = name.chars().rev().collect();
        if name.starts_with("wgpu") {
            out.push(name);
        }
    }
    out
}

/// Every function of the three headers is declared, and nothing else is.
#[test]
fn the_bindings_declare_every_function_of_the_headers() {
    let bindings = bindings();
    let mut declared = BTreeSet::new();
    for (path, least) in [
        (format!("{DESKTOP}/webgpu-headers/webgpu.h"), 200),
        (format!("{DESKTOP}/wgpu.h"), 20),
        (format!("{WEB}/webgpu/webgpu.h"), 200),
    ] {
        let functions = header_functions(&path);
        assert!(functions.len() >= least, "{path}: {}", functions.len());
        declared.extend(functions);
    }
    let missing: Vec<&String> =
        declared.iter().filter(|name| !bindings.functions.contains(*name)).collect();
    assert!(missing.is_empty(), "declared in the headers but not bound: {missing:?}");
    let extra: Vec<&String> =
        bindings.functions.iter().filter(|name| !declared.contains(*name)).collect();
    assert!(extra.is_empty(), "bound but not declared in a header: {extra:?}");
    assert!(bindings.skipped.is_empty(), "{:?}", bindings.skipped);
}

/// What the headers are told before they are read: the tables of function pointers
/// (`WGPUProc..`) repeat every function and are for loading the library at run time.
const PROLOGUE: &str = "#define WGPU_SKIP_PROCS\n";

/// Writes `native/api/wgpu_api.json` (wgpu-native's `webgpu.h` and `wgpu.h`) and
/// `native/api/wgpu_web_api.json` (emdawnwebgpu's `webgpu.h`) from the headers. Needs clang,
/// and runs on macOS when either is updated:
/// `EBE_DUMP_WGPU_API=1 cargo test -p ebe-engine --test wgpu dump_api -- --ignored`.
#[test]
#[ignore = "describes the WebGPU headers anew, with clang"]
fn dump_api() {
    if std::env::var_os("EBE_DUMP_WGPU_API").is_none() {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("ebe-wgpu-dump-{}", std::process::id()));
    let (desktop, web) = (repo(DESKTOP), repo(WEB));
    let jobs = [
        ("wgpu_api.json", &["wgpu.h"][..], vec![desktop.clone(), desktop.join("webgpu-headers")]),
        ("wgpu_web_api.json", &["webgpu/webgpu.h"][..], vec![web.clone(), web.join("webgpu")]),
    ];
    for (file, includes, dirs) in jobs {
        let lib = dump::Library {
            includes,
            search: dirs.clone(),
            headers: dirs,
            prefixes: &["WGPU", "wgpu"],
            platform: &[],
            prologue: PROLOGUE,
            marker: "WGPU_EXPORT ",
            init_marker: "_wgpu_MAKE_INIT_STRUCT(",
        };
        let json = dump::dump(&lib, &scratch);
        // wgpu-native's own header declares its functions without a word before them
        let mut api: serde_json::Value = serde_json::from_str(&json).unwrap();
        for f in api["functions"].as_array_mut().unwrap() {
            if f.get("header").is_none() {
                f["header"] = serde_json::json!("wgpu.h");
            }
        }
        let mut json = serde_json::to_string_pretty(&api).unwrap();
        json.push('\n');
        let dir = repo("vendor/wgpu/native").join("api");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), json).unwrap();
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

/// A manifest for a program that depends on the wgpu package.
fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\nwgpu = {{ path = '{}' }}\n",
        repo("vendor/wgpu").display()
    )
}

/// The C API as it is: an instance, an adapter and a device without a window, each request
/// answered by an Ebe function that C calls with a struct by value; then the device's
/// limits and a buffer. The package is wgpu-native, built by cargo and linked.
#[test]
#[ignore = "builds wgpu with cargo"]
fn the_c_api_makes_a_device_without_a_window() {
    let ws = common::Workspace::with_manifest(
        &manifest("gpu"),
        &[("src/main.ebe", include_str!("fixtures/wgpu_c_api.ebe"))],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{}", out.stdout);
    assert_eq!(lines[0], "adapter: status 1, found true");
    assert!(lines[1].starts_with("backend ") && !lines[1].ends_with("device ``"), "{}", out.stdout);
    assert_eq!(lines[2], "device: status 1, found true");
    assert!(lines[3].starts_with("limits: status 1, "), "{}", out.stdout);
    assert_eq!(lines[4..], ["buffer of 256 bytes", "done"]);
}

/// The package's own layer over the C API, and a program that uses most of it, type-check.
/// This builds nothing: no cargo, no graphics.
#[test]
fn the_package_and_a_program_check_cleanly() {
    let ws = common::Workspace::with_manifest(
        &manifest("offscreen"),
        &[("src/main.ebe", include_str!("fixtures/wgpu_offscreen.ebe"))],
    );
    let engine = ws.engine();
    let problems: Vec<String> = engine
        .diagnostics(ebe_engine::View::Disk)
        .iter()
        .flat_map(|(path, found)| {
            found
                .iter()
                .map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The functions of `webgpu.h` that wgpu-native declares and stops the program in.
fn unimplemented() -> Vec<String> {
    let mut names = Vec::new();
    for file in ["unimplemented.rs", "lib.rs"] {
        let source = read(&format!("vendor/wgpu/native/wgpu-native/src/{file}"));
        for rest in source.split("extern \"C\" fn ").skip(1) {
            // such a function's body is the one statement
            let body = rest.split_once("{\n").map_or("", |(_, body)| body.trim_start());
            if body.starts_with("unimplemented!(") {
                names.push(rest.split('(').next().unwrap().trim().to_string());
            }
        }
    }
    for known in ["wgpuInstanceWaitAny", "wgpuDeviceSetLabel", "wgpuBufferReadMappedRange"] {
        assert!(names.iter().any(|n| n == known), "{known} is not among {names:?}");
    }
    names
}

/// The package's own layer calls none of the functions wgpu-native stops the program in:
/// a label goes in a descriptor, a request waits by polling and not by `wgpuInstanceWaitAny`.
/// The list is read from wgpu-native's source, so it follows a new version.
#[test]
fn the_package_calls_nothing_wgpu_native_lacks() {
    let lacking = unimplemented();
    let mut files = 0;
    for entry in std::fs::read_dir(repo("vendor/wgpu/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "ebe") {
            files += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            for name in &lacking {
                assert!(
                    !text.contains(&format!("sys::{name}(")),
                    "{} calls {name}",
                    path.display()
                );
            }
        }
    }
    assert!(files >= 9, "{files} files");
    // and what the package says of them names them all
    let said = read("vendor/wgpu/src/sys/sys.ebe");
    for name in &lacking {
        assert!(
            said.contains(name.as_str()) || name.ends_with("SetLabel"),
            "sys.ebe does not name {name}"
        );
    }
}

/// The package's own layer end to end, without a window: a device; a shader with a mistake
/// and a pipeline that does not fit, each an error with words; a triangle with a uniform, a
/// texture written through the queue and a sampler; two instanced squares under a depth
/// test, from an index buffer; a compute pass; texels and numbers read back through mapped
/// buffers, waiting and not; an error outside a scope kept by the device.
#[test]
#[ignore = "builds wgpu with cargo"]
fn a_program_draws_into_textures_and_reads_them_back() {
    let ws = common::Workspace::with_manifest(
        &manifest("offscreen"),
        &[("src/main.ebe", include_str!("fixtures/wgpu_offscreen.ebe"))],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    // the fixture is checked out with CRLF where git converts line endings
    assert_eq!(
        out.stdout.replace("\r\n", "\n"),
        include_str!("fixtures/wgpu_offscreen.txt").replace("\r\n", "\n"),
        "{}",
        out.stderr
    );
}

/// `vendor/wgpu_sdl3` and `vendor/wgpu_sdl3/examples/triangle` type-check for this system: the surface of
/// an SDL window is made differently on each. This builds nothing.
#[test]
fn the_window_package_and_its_example_check_cleanly() {
    let ws = common::Workspace::with_manifest(
        &window_manifest("triangle"),
        &[("src/main.ebe", &read("vendor/wgpu_sdl3/examples/triangle/main.ebe"))],
    );
    let engine = ws.engine();
    let problems: Vec<String> = engine
        .diagnostics(ebe_engine::View::Disk)
        .iter()
        .flat_map(|(path, found)| {
            found
                .iter()
                .map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// A manifest for a program that draws with wgpu in an SDL window.
fn window_manifest(name: &str) -> String {
    format!(
        "{}sdl3 = {{ path = '{}' }}\nwgpu_sdl3 = {{ path = '{}' }}\n",
        manifest(name),
        repo("vendor/sdl3").display(),
        repo("vendor/wgpu_sdl3").display()
    )
}

/// `vendor/wgpu_sdl3/examples/triangle` opens a window, makes its surface and shows frames without an
/// error of the device's. A window that is covered or on another desktop gets no frames
/// from the system (macOS gives a hidden window none): the example says so and the test
/// takes it, since the picture itself is checked in a browser (`tests/web.rs` of `ebe`).
#[test]
#[ignore = "builds wgpu and SDL, and opens a window"]
fn the_triangle_example_opens_a_window() {
    let ws = common::Workspace::with_manifest(
        &window_manifest("triangle"),
        &[("src/main.ebe", &read("vendor/wgpu_sdl3/examples/triangle/main.ebe"))],
    );
    let out = common::run_workspace_with(&ws, &["--frames", "10"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}{}", out.stdout, out.stderr);
    let drew = lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors");
    assert!(
        drew || lines[0] == "the window is not on the screen: nothing was drawn",
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "done");
}

/// A program links wgpu and iroh: two libraries cargo builds from Rust, each with Rust's
/// standard library in its archive, and both big.
#[test]
#[ignore = "builds wgpu and iroh with cargo"]
fn wgpu_and_iroh_are_linked_into_one_program() {
    let main = r#"
use iroh::SecretKey;
use wgpu::sys;

fn main() {
    let key = SecretKey::generate();
    println("key of {} digits", key.to_hex().len());
    unchecked {
        let instance = sys::wgpuCreateInstance(null::<sys::WGPUInstanceDescriptor>());
        println("instance {}", instance != null::<sys::WGPUInstanceImpl>());
        sys::wgpuInstanceRelease(instance);
    }
}
"#;
    let manifest =
        format!("{}iroh = {{ path = '{}' }}\n", manifest("both"), repo("vendor/iroh").display());
    let ws = common::Workspace::with_manifest(&manifest, &[("src/main.ebe", main)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "key of 64 digits\ninstance true\n");
}

/// The structs the desktop's headers have, which is where this test runs.
fn desktop_structs(bindings: &c_bindings::Bindings) -> Vec<&c_bindings::StructInfo> {
    bindings.structs.iter().filter(|s| s.only.as_deref() != Some("web")).collect()
}

/// A C program that prints the size and alignment of every struct the bindings lay out,
/// the offset of every field, and the value the struct's initializer gives each number.
fn layout_in_c(bindings: &c_bindings::Bindings) -> String {
    let mut c = String::from(
        "#include <stdio.h>\n#include <stddef.h>\n#include <wgpu.h>\nint main(void) {\n",
    );
    for s in desktop_structs(bindings) {
        c.push_str(&format!(
            "    printf(\"{0} %zu %zu\\n\", sizeof({0}), _Alignof({0}));\n",
            s.name
        ));
        for (field, _, member) in &s.fields {
            c.push_str(&format!(
                "    printf(\"{0}.{field} %zu\\n\", offsetof({0}, {member}));\n",
                s.name
            ));
        }
    }
    c.push_str("    return 0;\n}\n");
    c
}

/// The same, as Ebe sees the declarations in `sys/ffi.ebe`.
fn layout_in_ebe(bindings: &c_bindings::Bindings) -> String {
    let mut e =
        String::from("use core::{alloc, dealloc};\nuse sys;\n\nfn main() {\n    unchecked {\n");
    for s in desktop_structs(bindings) {
        e.push_str(&format!(
            "        println(\"{0} {{}} {{}}\", size_of::<sys::{0}>(), align_of::<sys::{0}>());\n",
            s.name
        ));
        if s.fields.is_empty() {
            continue;
        }
        e.push_str(&format!("        let p = alloc::<sys::{}>(1);\n", s.name));
        for (field, ty, _) in &s.fields {
            e.push_str(&format!("        println(\"{0}.{field} {{}}\", (&(*p).{field}) as *{ty} as usize - p as usize);\n", s.name));
        }
        e.push_str("        dealloc(p);\n");
    }
    e.push_str("    }\n}\n");
    e
}

/// Every struct in `sys/ffi.ebe` has the size, the alignment and the field offsets the C
/// compiler gives it. The declarations are compiled as a package of their own, which links
/// nothing: no function of wgpu is called, so wgpu is not built.
#[test]
fn the_structs_are_laid_out_as_in_c() {
    let bindings = bindings();
    let dir = std::env::temp_dir().join(format!("ebe-wgpu-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, layout_in_c(&bindings)).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let out = std::process::Command::new(compiler)
        .arg("-I")
        .arg(repo(DESKTOP))
        .arg("-I")
        .arg(repo(DESKTOP).join("webgpu-headers"))
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let ws = common::Workspace::with_manifest(
        "[package]\nname = \"layout\"\n",
        // the enumerations and constants only have to compile
        &[
            ("src/main.ebe", &layout_in_ebe(&bindings)),
            ("src/sys/ffi.ebe", &bindings.ffi),
            ("src/enums.ebe", &bindings.enums),
        ],
    );
    let ebe = common::run_workspace(&ws);
    assert_eq!(ebe.code, 0, "{}", ebe.stderr);
    let mismatches: Vec<String> = c
        .lines()
        .zip(ebe.stdout.lines())
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("C: {a}   Ebe: {b}"))
        .collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!(c.lines().count(), ebe.stdout.lines().count());
}
