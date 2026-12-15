mod common;

use common::{Workspace, render};
use ebe_engine::{Backend, BuildOptions, BuildProfile};

const RELEASE: BuildOptions = BuildOptions {
    backend: Backend::Cranelift,
    profile: BuildProfile::Release,
    hot: false,
    standalone: false,
    custom_profile: None, instrument: ebe_engine::Instrument::None,
    cpu: ebe_engine::TargetCpu::Generic,
    cpu_given: false,
    lto: ebe_engine::Lto::None,
};

#[test]
fn release_profile_preserves_the_default_artifacts() {
    let ws = Workspace::single("fn main() {}");
    let engine = ws.engine();
    let dev = engine.build().output.unwrap();
    assert_eq!(dev, ws.path(&format!(".ebe/build/app{}", std::env::consts::EXE_SUFFIX)));
    engine.reset_counters();
    let release = engine.build_with(RELEASE).output.unwrap();
    assert_eq!(
        release,
        ws.path(&format!(".ebe/build-variants/release/cranelift/app{}", std::env::consts::EXE_SUFFIX))
    );
    let counters = engine.counters();
    assert_eq!(
        (counters.parse, counters.checked, counters.links),
        (0, 0, 1)
    );
    engine.reset_counters();
    assert_eq!(engine.build().output.as_ref(), Some(&dev));
    let counters = engine.counters();
    assert_eq!(
        (counters.objects, counters.instances, counters.links),
        (0, 0, 0)
    );
    assert!(release.is_file());
}

#[test]
fn math_builtins_do_not_leave_math_library_calls_in_the_objects() {
    use object::{Object, ObjectSymbol};

    let ws = Workspace::single(
        "fn main() {\n    let a = -2.0f32;\n    let b = 9.0f32;\n    let c = -2.0f64;\n    let d = 1.5f32;\n    println(\"{} {} {} {} {} {}\", a.abs(), b.sqrt(), c.abs(), d.floor(), d.ceil(), d.trunc());\n}\n",
    );
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    let objects = ebe_engine::state_dir(&ws.root, &ebe_engine::build_id(&ws.root)).join("obj").join("build");
    let lowered = ["fabsf", "sqrtf", "floorf", "ceilf", "truncf", "fabs", "sqrt", "floor", "ceil", "trunc"];
    for (name, bytes) in common::object_files(&objects) {
        let file = object::File::parse(&*bytes).unwrap();
        let leaked: Vec<&str> = file
            .symbols()
            .filter(|symbol| symbol.is_undefined())
            .filter_map(|symbol| symbol.name().ok())
            .filter(|name| lowered.contains(&name.trim_start_matches('_')))
            .collect();
        assert!(leaked.is_empty(), "{name} calls lowered math operations: {leaked:?}");
    }
}

#[cfg(feature = "llvm")]
const LLVM_RELEASE: BuildOptions = BuildOptions {
    backend: Backend::Llvm,
    profile: BuildProfile::Release,
    hot: false,
    standalone: false,
    custom_profile: None, instrument: ebe_engine::Instrument::None,
    cpu: ebe_engine::TargetCpu::Generic,
    cpu_given: false,
    lto: ebe_engine::Lto::None,
};

#[cfg(not(feature = "llvm"))]
#[test]
fn unavailable_llvm_has_a_setup_error() {
    let ws = Workspace::single("fn main() {}");
    let engine = ws.engine();
    let result = engine.build_with(BuildOptions {
        backend: Backend::Llvm,
        ..RELEASE
    });
    assert!(result.output.is_none());
    assert!(render(&ws.root, &result).contains("--features llvm"));
    assert!(engine.build().output.is_some());
}

#[cfg(feature = "llvm")]
#[test]
fn backend_variants_stay_warm_and_publish_only_successful_links() {
    use ebe_cache::Stage;
    use std::process::Command;

    let source = r#"
extern "C" { fn from_c() -> i32; }
fn main() { println("{}", unchecked { from_c() }); }
"#;
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n[native]\nsources = [\"value.c\"]\n",
        &[
            ("src/main.ebe", source),
            ("value.c", "int from_c(void) { return 42; }"),
        ],
    );
    ws.write("src/unused.ebe", "fn unused() -> i32 { 1 }");
    let build = |engine: &ebe_engine::Engine, options| {
        let result = engine.build_with(options);
        result
            .output
            .clone()
            .unwrap_or_else(|| panic!("{}", render(&ws.root, &result)))
    };
    let engine = ws.engine();
    let dev = build(&engine, BuildOptions::default());
    assert_eq!(engine.counters().native, 1);
    engine.reset_counters();
    let release = build(&engine, LLVM_RELEASE);
    assert_eq!(release, ws.path(&format!(".ebe/build-variants/release/llvm/app{}", std::env::consts::EXE_SUFFIX)));
    let counters = engine.counters();
    assert_eq!(
        (counters.parse, counters.checked, counters.native),
        (0, 0, 0)
    );
    assert!(counters.objects > 0 && counters.instances > 0 && counters.links == 1);
    engine.reset_counters();
    assert_eq!(build(&engine, BuildOptions::default()), dev);
    let counters = engine.counters();
    assert_eq!(
        (counters.objects, counters.instances, counters.links),
        (0, 0, 0)
    );
    drop(engine);

    let engine = ws.engine();
    assert_eq!(build(&engine, BuildOptions::default()), dev);
    assert_eq!(build(&engine, LLVM_RELEASE), release);
    let counters = engine.counters();
    assert_eq!(
        (
            counters.checked,
            counters.native,
            counters.objects,
            counters.instances,
            counters.links
        ),
        (0, 0, 0, 0, 0)
    );
    // each variant's build memo answers a restarted engine without planning; the link after
    // the program is removed, below, takes the objects from the cache
    assert_eq!(counters.plans, 0);
    std::fs::remove_file(&release).unwrap();
    engine.reset_counters();
    assert_eq!(build(&engine, LLVM_RELEASE), release);
    let counters = engine.counters();
    assert_eq!(
        (counters.objects, counters.instances, counters.links),
        (0, 0, 1)
    );

    ws.write("src/main.ebe", &source.replace("from_c()", "missing()"));
    let failed = engine.build_with(LLVM_RELEASE);
    assert!(failed.output.is_none());
    assert!(render(&ws.root, &failed).contains("linking failed"));
    assert_eq!(Command::new(&release).output().unwrap().stdout, b"42\n");
    assert_eq!(Command::new(&dev).output().unwrap().stdout, b"42\n");

    ws.write(
        "src/main.ebe",
        &source.replace("from_c() });", "from_c() + 1 });"),
    );
    std::fs::remove_file(ws.path("src/unused.ebe")).unwrap();
    assert_eq!(build(&engine, LLVM_RELEASE), release);
    assert_eq!(Command::new(&release).output().unwrap().stdout, b"43\n");
    assert_eq!(Command::new(&dev).output().unwrap().stdout, b"42\n");
    assert!(
        !engine
            .cache()
            .keys(Stage::Objects)
            .iter()
            .any(|key| key.starts_with("src/unused.ebe"))
    );
}

#[cfg(feature = "llvm")]
#[test]
fn optimized_arithmetic_and_scalar_extern_function_pointers_match() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n[native]\nsources = [\"edge.c\"]\n",
        &[
            (
                "edge.c",
                "signed char narrow(signed char x, unsigned short y, _Bool ok) { return ok && y == 60000 ? x : 0; }\n_Bool invert(_Bool x) { return !x; }",
            ),
            (
                "src/main.ebe",
                r#"
extern "C" {
    fn narrow(x: i8, y: u16, ok: bool) -> i8;
    fn invert(x: bool) -> bool;
}

fn main() {
    let f = unchecked { narrow };
    let g = unchecked { invert };
    let neg = unchecked { f(-120, 60000, true) };
    let b = unchecked { g(false) };
    let min = -128i8;
    let max = 127i8;
    let sh = 10u8;
    let one = 1u8;
    let zero = 0.0f64;
    let nan = zero / zero;
    let infinity = 1.0 / zero;
    println("{} {} {} {} {} {}", neg, b, max + 1, min / -1, min % -1, one << sh);
    println("{} {} {} {}", nan == nan, nan != nan, nan as i32, infinity as i32);
}
"#,
            ),
        ],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "-120 true -128 -128 0 4\nfalse true 0 2147483647\n"
    );
}

#[cfg(feature = "llvm")]
#[test]
fn optimized_integer_traps_survive_dead_code_elimination() {
    for expression in ["1i32 / zero", "1u32 % (zero as u32)"] {
        let ws = Workspace::single(&format!(
            "fn main() {{ let zero = 0i32; let unused = {expression}; }}"
        ));
        let out = common::run_workspace(&ws);
        let abort_code = if cfg!(windows) { 3 } else { -1 };
        assert_eq!(out.code, abort_code, "{expression}: {out:?}");
        assert!(out.stderr.contains("division by zero"), "{out:?}");
    }
}
