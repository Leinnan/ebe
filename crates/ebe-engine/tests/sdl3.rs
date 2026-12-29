//! The SDL packages (`vendor/sdl3`, `vendor/sdl3_image`, `vendor/sdl3_ttf`,
//! `vendor/sdl3_mixer`, `vendor/imgui_sdl3`).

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

/// What the API descriptions' C programs start with: SDL_main.h would otherwise bring in a
/// `main` of its own on some systems.
const SDL_PROLOGUE: &str = "#define SDL_MAIN_HANDLED 1\n";

/// How SDL's API becomes `vendor/sdl3`.
fn sdl3_config() -> Config<'static> {
    Config {
        package: "sdl3",
        title: "SDL 3.4.20",
        renames: &[("SDLK_", "KEY_"), ("SDL_", "")],
        // `SDL_Keymod` is a `Uint16` and joystick hats are `Uint8`s
        constant_types: &[("SDL_KMOD_", "u16"), ("SDL_HAT_", "u8")],
        not_bound: &[(
            "SDL_main",
            "the program's own function, which SDL_main.h asks for on some systems",
        )],
        test: "sdl3",
        ..Default::default()
    }
}

/// How SDL_image, SDL_ttf and SDL_mixer become their packages; their functions take SDL's
/// types, which `vendor/sdl3` declares.
fn satellite_config<'a>(
    package: &'a str,
    title: &'a str,
    renames: &'a [(&'a str, &'a str)],
    sdl3_api: &'a str,
) -> Config<'a> {
    // `TTF_FontStyleFlags` is a `Uint32`
    Config {
        package,
        title,
        renames,
        constant_types: &[("TTF_STYLE_", "u32")],
        foreign: Some(("sdl3", sdl3_api)),
        test: "sdl3",
        ..Default::default()
    }
}

/// The bindings of each SDL package, generated from its API description.
fn all_bindings() -> Vec<(&'static str, c_bindings::Bindings)> {
    let sdl3_api = read("vendor/sdl3/native/api/sdl3_api.json");
    let configs = [
        ("sdl3", sdl3_config()),
        (
            "sdl3_image",
            satellite_config(
                "sdl3_image",
                "SDL_image 3.4.8",
                &[("IMG_", ""), ("SDL_IMAGE_", "")],
                &sdl3_api,
            ),
        ),
        (
            "sdl3_ttf",
            satellite_config(
                "sdl3_ttf",
                "SDL_ttf 3.2.2",
                &[("TTF_", ""), ("SDL_TTF_", "")],
                &sdl3_api,
            ),
        ),
        (
            "sdl3_mixer",
            satellite_config(
                "sdl3_mixer",
                "SDL_mixer 3.2.4",
                &[("MIX_", ""), ("SDL_MIXER_", "")],
                &sdl3_api,
            ),
        ),
    ];
    configs
        .into_iter()
        .map(|(package, config)| {
            (
                package,
                c_bindings::generate(
                    &read(&format!("vendor/{package}/native/api/{package}_api.json")),
                    &config,
                ),
            )
        })
        .collect()
}

/// `src/sys/ffi.ebe` and `src/enums.ebe` of each SDL package are what the generator makes of
/// `native/api/*.json`. With `UPDATE_EXPECT` set, the files are rewritten instead.
#[test]
fn the_bindings_are_generated_from_the_api_descriptions() {
    for (package, bindings) in all_bindings() {
        // SDL's inline functions are left out, not given symbols
        assert!(bindings.inline.is_none());
        let files = [
            (format!("vendor/{package}/src/sys/ffi.ebe"), &bindings.ffi),
            (format!("vendor/{package}/src/enums.ebe"), &bindings.enums),
        ];
        if std::env::var_os("UPDATE_EXPECT").is_some() {
            for (path, text) in files {
                let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            continue;
        }
        for (path, text) in files {
            assert!(
                read(&path) == *text,
                "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test sdl3`"
            );
        }
    }
}

/// The functions an SDL header declares with `extern SDL_DECLSPEC`, by header.
fn header_functions(dir: &str, skip_prefix: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(repo(dir)).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    for file in files {
        let header = file.file_name().unwrap().to_string_lossy().to_string();
        if !header.ends_with(".h") || (!skip_prefix.is_empty() && header.starts_with(skip_prefix)) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let mut rest = text.as_str();
        while let Some(at) = rest.find("extern SDL_DECLSPEC") {
            rest = &rest[at..];
            let end = rest.find(';').unwrap();
            // the name follows `SDLCALL`; attributes such as `SDL_ALLOC_SIZE(1)` may come before
            let decl = &rest[..end];
            let after = &decl
                [decl.find("SDLCALL").expect("a function without SDLCALL") + "SDLCALL".len()..];
            let name: String = after
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            out.push((name, header.clone()));
            rest = &rest[end..];
        }
    }
    out
}

/// What SDL declares only for other systems than the one the API was described on (macOS),
/// or as macros, by name prefix or name.
const NOT_ON_MACOS: &[(&str, &str)] = &[
    ("SDL_GetAndroid", "Android only"),
    ("SDL_RequestAndroidPermission", "Android only"),
    ("SDL_SendAndroid", "Android only"),
    ("SDL_ShowAndroidToast", "Android only"),
    ("SDL_IsChromebook", "Android only"),
    ("SDL_IsDeXMode", "Android only"),
    ("SDL_SetiOS", "iOS only"),
    ("SDL_OnApplicationDidChangeStatusBarOrientation", "iOS only"),
    ("SDL_GDK", "Xbox (GDK) only"),
    ("SDL_GetGDK", "Xbox (GDK) only"),
    ("SDL_GetDXGIOutputInfo", "Windows only"),
    ("SDL_GetDirect3D9AdapterIndex", "Windows only"),
    ("SDL_SetWindowsMessageHook", "Windows only"),
    ("SDL_RegisterApp", "Windows only"),
    ("SDL_UnregisterApp", "Windows only"),
    ("SDL_SetLinuxThreadPriority", "Linux only"),
    ("SDL_CreateThread", "a macro over SDL_CreateThreadRuntime, which is declared"),
];

/// Every function of the headers (but SDL's test library's) is declared, or left out for a
/// reason the bindings or this test give.
#[test]
fn the_bindings_declare_every_function_of_the_headers() {
    let headers = [
        "vendor/sdl3/native/SDL/include/SDL3",
        "vendor/sdl3_image/native/SDL_image/include/SDL3_image",
        "vendor/sdl3_ttf/native/SDL_ttf/include/SDL3_ttf",
        "vendor/sdl3_mixer/native/SDL_mixer/include/SDL3_mixer",
    ];
    for ((package, bindings), dir) in all_bindings().into_iter().zip(headers) {
        let header = header_functions(dir, "SDL_test");
        assert!(header.len() > 40, "{package}: {}", header.len());
        let skipped: BTreeSet<&str> = bindings.skipped.iter().map(|(n, _)| n.as_str()).collect();
        let mut missing = Vec::new();
        for (name, file) in &header {
            if bindings.functions.contains(name) || skipped.contains(name.as_str()) {
                continue;
            }
            if NOT_ON_MACOS.iter().any(|(prefix, _)| name.starts_with(prefix)) {
                continue;
            }
            missing.push(format!("{name} ({file})"));
        }
        assert!(
            missing.is_empty(),
            "{package}: declared in the headers but not bound: {missing:?}"
        );
        let declared: BTreeSet<&str> = header.iter().map(|(n, _)| n.as_str()).collect();
        let extra: Vec<&String> =
            bindings.functions.iter().filter(|n| !declared.contains(n.as_str())).collect();
        assert!(
            extra.is_empty(),
            "{package}: bound but not declared with `extern SDL_DECLSPEC`: {extra:?}"
        );
        assert!(bindings.skipped.len() < 40, "{package}: {:?}", bindings.skipped);
    }
}

/// The macros SDL defines for the system it is compiled on, which are no part of its API.
const PLATFORM_MACROS: &[&str] = &[
    "SDL_PLATFORM_",
    "SDL_PRI",
    "SDL_SCN",
    "SDL_LINE",
    "SDL_FILE",
    "SDL_FUNCTION",
    "SDL_BYTEORDER",
    "SDL_FLOATWORDORDER",
    "SDL_LIL_ENDIAN",
    "SDL_BIG_ENDIAN",
    "SDL_ASSERT_LEVEL",
    "SDL_DEFAULT_ASSERT_LEVEL",
    "SDL_SIZE_MAX",
    "SDL_MAIN_",
    "SDL_HAS_",
    "SDL_DISABLE_",
    "SDL_NULL_WHILE_LOOP_CONDITION",
    "SDL_WIKI_",
    "SDL_ALTIVEC",
    "SDL_NEON",
    "SDL_SSE",
    "SDL_AVX",
    "SDL_MMX",
    "SDL_LSX",
    "SDL_LASX",
    "SDL_TARGETING",
    "SDL_NOLONGLONG",
    "SDL_THREAD_ANNOTATION",
    "SDL_DYNAMIC_API",
    "SDL_BEGIN_",
    "SDL_END_",
    // `(size_t)-1` and the like, whose width is the system's
    "SDL_ICONV_",
];

/// Writes `native/api/*.json` of each SDL package from its headers. Needs clang, and runs on
/// macOS when SDL is updated:
/// `EBE_DUMP_SDL_API=1 cargo test -p ebe-engine --test sdl3 dump_api -- --ignored`.
#[test]
#[ignore = "describes SDL's headers anew, with clang"]
fn dump_api() {
    if std::env::var_os("EBE_DUMP_SDL_API").is_none() {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("ebe-sdl-dump-{}", std::process::id()));
    let sdl_include = repo("vendor/sdl3/native/SDL/include");
    let satellites: [(&str, &str, &[&str], &[&str]); 3] = [
        ("sdl3_image", "SDL_image/include", &["SDL3_image/SDL_image.h"], &["IMG_", "SDL_IMAGE_"]),
        (
            "sdl3_ttf",
            "SDL_ttf/include",
            &["SDL3_ttf/SDL_ttf.h", "SDL3_ttf/SDL_textengine.h"],
            &["TTF_", "SDL_TTF_"],
        ),
        ("sdl3_mixer", "SDL_mixer/include", &["SDL3_mixer/SDL_mixer.h"], &["MIX_", "SDL_MIXER_"]),
    ];
    let mut jobs = vec![(
        "sdl3",
        dump::Library {
            includes: &["SDL3/SDL.h", "SDL3/SDL_main.h", "SDL3/SDL_vulkan.h"],
            search: vec![sdl_include.clone()],
            headers: vec![sdl_include.join("SDL3")],
            prefixes: &["SDL_", "SDLK_"],
            platform: PLATFORM_MACROS,
            prologue: SDL_PROLOGUE,
            marker: "SDLCALL ",
            init_marker: "",
        },
    )];
    for (package, include, includes, prefixes) in satellites {
        let own = repo(&format!("vendor/{package}/native/{include}"));
        let headers = vec![own.join(includes[0].split('/').next().unwrap())];
        let search = vec![own, sdl_include.clone()];
        let lib = dump::Library {
            includes,
            search,
            headers,
            prefixes,
            platform: &[],
            prologue: SDL_PROLOGUE,
            marker: "SDLCALL ",
            init_marker: "",
        };
        jobs.push((package, lib));
    }
    for (package, lib) in jobs {
        let json = dump::dump(&lib, &scratch.join(package));
        let dir = repo(&format!("vendor/{package}/native")).join("api");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{package}_api.json")), json).unwrap();
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

/// A manifest for a program that depends on the named packages of `vendor/`.
fn manifest(name: &str, packages: &[&str]) -> String {
    let mut text = format!("[package]\nname = \"{name}\"\n\n[dependencies]\n");
    for package in packages {
        text.push_str(&format!(
            "{package} = {{ path = '{}' }}\n",
            repo(&format!("vendor/{package}")).display()
        ));
    }
    text
}

/// A C program that prints the size and alignment of every struct the bindings lay out, and
/// the offset of every field.
fn layout_in_c(includes: &[&str], bindings: &c_bindings::Bindings) -> String {
    let mut c =
        String::from("#include <stdio.h>\n#include <stddef.h>\n#define SDL_MAIN_HANDLED 1\n");
    for include in includes {
        c.push_str(&format!("#include <{include}>\n"));
    }
    c.push_str("int main(void) {\n");
    for s in &bindings.structs {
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
fn layout_in_ebe(package: &str, bindings: &c_bindings::Bindings) -> String {
    let mut e = format!("use core::{{alloc, dealloc}};\nuse {package}::sys;\n");
    if package != "sdl3" {
        // the satellites' structs have fields of SDL's types
        e.push_str("use sdl3;\n");
    }
    e.push_str("\nfn main() {\n    unchecked {\n");
    for s in &bindings.structs {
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

/// Compares the layout C gives the structs of `package` with Ebe's.
fn check_layout(
    package: &str,
    packages: &[&str],
    includes: &[&str],
    search: &[PathBuf],
    bindings: &c_bindings::Bindings,
) {
    let dir = std::env::temp_dir().join(format!("ebe-{package}-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, layout_in_c(includes, bindings)).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let mut cmd = std::process::Command::new(compiler);
    for dir in search {
        cmd.arg("-I").arg(dir);
    }
    let out = cmd.arg(&source).arg("-o").arg(&exe).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let ws = common::Workspace::with_manifest(
        &manifest("layout", packages),
        &[("src/main.ebe", &layout_in_ebe(package, bindings))],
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

/// Every struct in the `sys/ffi.ebe` of each SDL package has the size, the alignment and
/// the field offsets the C compiler gives it. Builds SDL, so it runs on request:
/// `cargo test -p ebe-engine --test sdl3 -- --ignored`.
#[test]
#[ignore = "builds SDL from source"]
fn the_structs_are_laid_out_as_in_c() {
    let sdl_include = repo("vendor/sdl3/native/SDL/include");
    for (package, bindings) in all_bindings() {
        let (includes, own): (&[&str], Option<&str>) = match package {
            "sdl3" => (&["SDL3/SDL.h", "SDL3/SDL_main.h", "SDL3/SDL_vulkan.h"], None),
            "sdl3_image" => {
                (&["SDL3_image/SDL_image.h"], Some("vendor/sdl3_image/native/SDL_image/include"))
            }
            "sdl3_ttf" => (
                &["SDL3_ttf/SDL_ttf.h", "SDL3_ttf/SDL_textengine.h"],
                Some("vendor/sdl3_ttf/native/SDL_ttf/include"),
            ),
            _ => (&["SDL3_mixer/SDL_mixer.h"], Some("vendor/sdl3_mixer/native/SDL_mixer/include")),
        };
        if bindings.structs.is_empty() {
            continue;
        }
        let mut search = vec![sdl_include.clone()];
        search.extend(own.map(repo));
        let packages: Vec<&str> =
            if package == "sdl3" { vec!["sdl3"] } else { vec!["sdl3", package] };
        check_layout(package, &packages, includes, &search, &bindings);
    }
}

/// Each manifest lists only sources that are there.
#[test]
fn the_manifests_list_sources_that_exist() {
    for package in ["sdl3", "sdl3_image", "sdl3_ttf", "sdl3_mixer", "imgui_sdl3"] {
        let manifest = read(&format!("vendor/{package}/ebe.toml"));
        let mut count = 0;
        for line in manifest.lines().map(str::trim) {
            let Some(source) = line.strip_prefix('"').and_then(|l| l.split('"').next()) else {
                continue;
            };
            if !(source.ends_with(".c") || source.ends_with(".cpp") || source.ends_with(".m")) {
                continue;
            }
            assert!(
                repo(&format!("vendor/{package}")).join(source).is_file(),
                "vendor/{package} lists {source}"
            );
            count += 1;
        }
        assert!(count >= 4, "{package}: {count} sources");
    }
}

/// The driver macros are features of `sdl3`, not unconditional defines of the committed
/// configuration headers: a build that turns a driver off must leave it out.
#[test]
fn driver_macros_are_features_of_sdl3() {
    let manifest: ebe_engine::Manifest = toml::from_str(&read("vendor/sdl3/ebe.toml")).unwrap();
    fn collect(native: &ebe_engine::Native, named: &mut Vec<String>) {
        named.extend(native.feature_defines.keys().cloned());
        for section in [
            &native.macos,
            &native.linux,
            &native.windows,
            &native.desktop,
            &native.emscripten,
            &native.apple,
            &native.ios,
            &native.android,
        ]
        .into_iter()
        .flatten()
        {
            collect(section, named);
        }
    }
    let mut named = Vec::new();
    collect(manifest.native.as_ref().unwrap(), &mut named);
    assert!(named.len() >= 20, "{} drivers", named.len());
    for name in named {
        assert!(
            manifest.features.contains_key(&name),
            "feature `{name}` has defines but is not declared"
        );
    }
    // iOS' BLE gamepad backend is a feature: neither macro may be unconditional in the header.
    let ios = manifest.native.as_ref().unwrap().ios.as_ref().unwrap();
    assert_eq!(
        ios.feature_defines.get("bluetooth"),
        Some(&vec!["SDL_JOYSTICK_HIDAPI=1".to_string()])
    );
    assert_eq!(
        ios.feature_defines_off.get("bluetooth"),
        Some(&vec!["SDL_HIDAPI_DISABLED=1".to_string()])
    );
    assert_eq!(ios.feature_frameworks.get("bluetooth"), Some(&vec!["CoreBluetooth".to_string()]));
    assert!(
        manifest.features.contains_key("bluetooth"),
        "the iOS bluetooth feature must be declared"
    );
    let ios_header = read("vendor/sdl3/native/config/ios/SDL_build_config.h");
    assert!(
        !ios_header.lines().any(|l| l.starts_with("#define SDL_JOYSTICK_HIDAPI")
            || l.starts_with("#define SDL_HIDAPI_DISABLED")
            || l.starts_with("/* #undef SDL_HIDAPI_DISABLED */")),
        "ios: a HIDAPI macro is still set by the configuration header"
    );
    for os in ["linux", "macos", "ios", "android", "emscripten"] {
        let header = read(&format!("vendor/sdl3/native/config/{os}/SDL_build_config.h"));
        assert!(
            !header.lines().any(|l| l.starts_with("#define SDL_VIDEO_DRIVER_")
                || l.starts_with("#define SDL_AUDIO_DRIVER_")
                || l.starts_with("#define SDL_CAMERA_DRIVER_")),
            "{os}: a driver is still defined unconditionally"
        );
    }
}

/// A program on all the SDL packages, run without a display or speakers: SDL's dummy video
/// and audio drivers and the software renderer.
const HEADLESS: &str = r#"
use imgui;
use imgui_sdl3::App;
use sdl3;
use sdl3::{AudioSpec, Color, Event, FRect, Rect, Surface};
use sdl3_image;
use sdl3_mixer;
use sdl3_mixer::Mixer;
use sdl3_ttf;
use sdl3_ttf::{Font, Text, TextEngine};

fn count_lit(shot: Surface, w: i32, h: i32) -> i32 {
    let mut lit = 0;
    for y in 0..h {
        for x in 0..w {
            if let Some(c) = shot.read_pixel(x, y) {
                if c.r > 100 && c.g > 100 {
                    lit += 1;
                }
            }
        }
    }
    lit
}

fn main(args: Vec<String>) {
    sdl3::set_hint(sdl3::HINT_VIDEO_DRIVER, "dummy");
    sdl3::set_hint(sdl3::HINT_AUDIO_DRIVER, "dummy");
    sdl3::init(sdl3::INIT_AUDIO).unwrap();
    println("versions {:?} {:?} {:?} {:?}", sdl3::version(), sdl3_image::version(), sdl3_ttf::version(), sdl3_mixer::version());

    // a window, an ImGui frame and SDL's own drawing
    let app = App::new("headless", 200, 120).unwrap();
    let renderer = app.renderer();
    assert(app.begin_frame());
    imgui::begin("Panel");
    imgui::text("hello");
    imgui::end();
    renderer.set_draw_color(Color::rgb(10, 20, 30));
    renderer.clear();
    renderer.set_draw_color(Color::rgb(200, 100, 50));
    renderer.fill_rect(FRect::new(150.0, 80.0, 20.0, 20.0));
    renderer.set_draw_color(Color::white());
    renderer.debug_text(4.0, 100.0, "SDL");
    app.draw_ui();
    let shot = renderer.read_pixels(None).unwrap();
    println("rect {:?} clear {:?} text {}", shot.read_pixel(160, 90), shot.read_pixel(195, 5), count_lit(shot, 40, 120) > 10);
    shot.destroy();
    renderer.present();

    // events come back as `Event`s
    let kind = sdl3::register_event();
    sdl3::push_user_event(kind, 42);
    sdl3::push_quit();
    let mut seen = Vec::new();
    while let Some(e) = sdl3::poll_event() {
        match e {
            Event::User { code, .. } => seen.push(format("user {}", code)),
            Event::Quit => seen.push(String::from("quit")),
            _ => {}
        }
    }
    println("events {:?}", seen);
    println("rects {:?}", Rect::new(0, 0, 10, 10).intersection(Rect::new(5, 5, 10, 10)));

    // a PNG written and read back
    let png = format("{}/headless.png", args[1]);
    let s = Surface::new(4, 4, sdl3::PIXELFORMAT_RGBA32).unwrap();
    s.fill(None, Color::rgb(1, 2, 3));
    s.write_pixel(2, 1, Color::rgba(250, 128, 7, 200));
    sdl3_image::save_png(s, png.as_str()).unwrap();
    s.destroy();
    let back = sdl3_image::load(png.as_str()).unwrap();
    println("png {}x{} {:?} {:?}", back.width(), back.height(), back.read_pixel(0, 0), back.read_pixel(2, 1));
    back.destroy();

    // text, as a surface and through the renderer's text engine
    sdl3_ttf::init().unwrap();
    let font = Font::open(args[2].as_str(), 24.0).unwrap();
    let (w, h) = font.size_of("Hello");
    let surface = font.render_blended("Hello", Color::white()).unwrap();
    println("text {} {} {}", w > 30 && h > 20, surface.width() == w, surface.height() == h);
    surface.destroy();
    let engine = TextEngine::for_renderer(renderer).unwrap();
    let text = Text::new(engine, font, "Drawn").unwrap();
    text.set_color(Color::rgb(255, 255, 0));
    renderer.set_draw_color(Color::black());
    renderer.clear();
    text.draw(4.0, 4.0);
    let shot = renderer.read_pixels(None).unwrap();
    println("engine {}", count_lit(shot, 100, 40) > 20);
    shot.destroy();
    text.destroy();
    engine.destroy();
    font.close();
    sdl3_ttf::quit();

    // a sine wave mixed into memory
    sdl3_mixer::init().unwrap();
    let mixer = Mixer::open_memory(AudioSpec::new(sdl3::AUDIO_S16, 1, 8000)).unwrap();
    let tone = mixer.sine_wave(440, 0.5, 100).unwrap();
    mixer.play(tone);
    let pcm = mixer.generate(800);
    let mut loud = 0;
    let mut i = 0;
    while i + 1 < pcm.len() {
        let v = (pcm[i] as i32 | ((pcm[i + 1] as i32) << 8)) as i16;
        if v > 8000 || v < -8000 {
            loud += 1;
        }
        i += 2;
    }
    println("mixer {} {:?}", loud > 50, tone.duration_ms());
    tone.destroy();
    mixer.destroy();
    sdl3_mixer::quit();
}
"#;

/// The SDL packages built together and used without a display. Builds SDL, so it runs on
/// request: `cargo test -p ebe-engine --test sdl3 -- --ignored`.
#[test]
#[ignore = "builds SDL from source"]
fn the_packages_work_without_a_display() {
    let packages = ["sdl3", "sdl3_image", "sdl3_ttf", "sdl3_mixer", "imgui", "imgui_sdl3"];
    let ws = common::Workspace::with_manifest(
        &manifest("headless", &packages),
        &[("src/main.ebe", HEADLESS)],
    );
    let scratch = std::env::temp_dir().join(format!("ebe-sdl-headless-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let font = repo("vendor/imgui_sdl3/examples/sketch/assets/DroidSans.ttf");
    let out =
        common::run_workspace_with(&ws, &[scratch.to_str().unwrap(), font.to_str().unwrap()], "");
    let _ = std::fs::remove_dir_all(&scratch);
    assert_eq!(out.code, 0, "{}\n{}", out.stdout, out.stderr);
    let expected = "versions (3, 4, 20) (3, 4, 8) (3, 2, 2) (3, 2, 4)\n\
                    rect Some(Color { r: 200, g: 100, b: 50, a: 255 }) clear Some(Color { r: 10, g: 20, b: 30, a: 255 }) text true\n\
                    events [\"user 42\", \"quit\"]\n\
                    rects Some(Rect { x: 5, y: 5, w: 5, h: 5 })\n\
                    png 4x4 Some(Color { r: 1, g: 2, b: 3, a: 255 }) Some(Color { r: 250, g: 128, b: 7, a: 200 })\n\
                    text true true true\n\
                    engine true\n\
                    mixer true Some(100)\n";
    assert_eq!(out.stdout, expected);
}
