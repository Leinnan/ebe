//! What the settings of a build profile do to the program: checks of indexing, slicing and
//! arithmetic, debug assertions, and what stays a development build whatever a package says.

mod common;

use common::{Workspace, run_built};
use ebe_engine::{Backend, BuildOptions, BuildProfile};

/// A project whose `geo` dependency says what its code is built with, and a `main` that
/// reads past the end of a vector and of an array, and leaks a block.
fn project(profiles: &str) -> Workspace {
    Workspace::with_manifest(
        &format!(
            "[package]\nname = \"app\"\n\n[dependencies]\ngeo = {{ path = \"deps/geo\" }}\n{profiles}"
        ),
        &[
            (
                "src/main.ebe",
                r#"use geo;

fn main(args: Vec<String>) {
    println("app: debug_assertions {} development {}", debug_assertions(), development_build());
    println("geo: debug_assertions {} development {}", geo::debug(), geo::development());
    let mut v: Vec<i32> = Vec::with_capacity(8);
    v.push(1);
    v.push(2);
    v.push(3);
    println("unchecked {}", unchecked { *v.as_slice().get_unchecked(5) });
    println("geo reads {}", geo::fifth(&v));
    if args.len() > 1 {
        let numbers = [1, 2, 3, 4];
        println("slice of {}", numbers[2..args.len() + 6].len());
        println("index {}", v[5]);
    }
    forget(Box::new(7));
}
"#,
            ),
            ("deps/geo/ebe.toml", "[package]\nname = \"geo\"\n"),
            (
                "deps/geo/src/geo.ebe",
                "pub fn debug() -> bool { debug_assertions() }\n\npub fn development() -> bool { development_build() }\n\n\
                 pub fn fifth(v: &Vec<i32>) -> i32 { if v.capacity() > 5 { v.as_slice()[5] } else { 0 } }\n",
            ),
        ],
    )
}

fn dev(backend: Backend) -> BuildOptions {
    BuildOptions { backend, ..BuildOptions::default() }
}

fn backends() -> Vec<Backend> {
    let mut all = vec![Backend::Cranelift];
    if cfg!(feature = "llvm") {
        all.push(Backend::Llvm);
    }
    all
}

/// Fresh memory from the debug allocator, read as an `i32`.
const FRESH: &str = "-1515870811";

#[test]
fn checks_stay_on_by_default() {
    let ws = project("");
    for backend in backends() {
        let out = run_built(&ws, dev(backend));
        assert!(out.stdout.starts_with("app: debug_assertions true development true\ngeo: debug_assertions true development true\n"), "{backend:?}: {out:?}");
        assert!(out.stdout.contains(&format!("unchecked {FRESH}\n")), "{backend:?}: {out:?}");
        // geo's own index of a vector of three
        assert_ne!(out.code, 0, "{backend:?}: {out:?}");
        assert!(
            out.stderr.contains("index out of bounds: the length is 3 but the index is 5"),
            "{backend:?}: {out:?}"
        );
    }
}

#[test]
fn a_package_built_without_checks_reads_past_the_end() {
    let ws =
        project("\n[profile.dev.package.geo]\nbounds_checks = false\ndebug_assertions = false\n");
    for backend in backends() {
        let out = run_built(&ws, dev(backend));
        assert_eq!(out.code, 0, "{backend:?}: {out:?}");
        assert!(
            out.stdout.contains("geo: debug_assertions false development true\n"),
            "{backend:?}: {out:?}"
        );
        assert!(
            out.stdout.contains("app: debug_assertions true development true\n"),
            "{backend:?}: {out:?}"
        );
        assert!(out.stdout.contains(&format!("geo reads {FRESH}\n")), "{backend:?}: {out:?}");
    }
}

#[test]
fn turning_debug_assertions_off_everywhere_keeps_the_debug_allocator() {
    let ws = project("\n[profile.dev]\ndebug_assertions = false\nbounds_checks = false\n");
    for backend in backends() {
        let out = run_built(&ws, dev(backend));
        assert!(
            out.stdout.contains("app: debug_assertions false development true\n"),
            "{backend:?}: {out:?}"
        );
        assert!(
            out.stdout.contains(&format!("geo reads {FRESH}\n")),
            "fresh memory still marked: {backend:?}: {out:?}"
        );
        // the leak is still reported when main returns, where leaks are looked for
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert!(out.stderr.contains("still allocated"), "{backend:?}: {out:?}");
        }
    }
}

#[test]
fn the_projects_own_code_without_checks_slices_and_indexes_past_the_end() {
    let ws = project(
        "\n[profile.dev]\nbounds_checks = false\n[profile.dev.package.\"*\"]\nbounds_checks = true\n",
    );
    for backend in backends() {
        let engine = ws.engine();
        let result = engine.build_with(dev(backend));
        let exe = result
            .output
            .clone()
            .unwrap_or_else(|| panic!("{}", common::render(&ws.root, &result)));
        let run =
            std::process::Command::new(exe).arg("past").env("EBE_BACKTRACE", "0").output().unwrap();
        let (stdout, stderr) =
            (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        // geo's index is still checked
        assert!(
            stderr.contains("the length is 3 but the index is 5"),
            "{backend:?}: {stdout}{stderr}"
        );
        assert!(!stdout.contains("slice of"), "{backend:?}: {stdout}");
    }
    let ws = project("\n[profile.dev]\nbounds_checks = false\n");
    let engine = ws.engine();
    let exe = engine.build().output.unwrap();
    let run =
        std::process::Command::new(exe).arg("past").env("EBE_BACKTRACE", "0").output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "{stdout}{}", String::from_utf8_lossy(&run.stderr));
    assert!(
        stdout.contains("slice of 6\n") && stdout.contains(&format!("index {FRESH}\n")),
        "{stdout}"
    );
}

#[test]
fn a_release_build_is_no_development_build() {
    let ws = project(
        "\n[profile.release.package.geo]\ndebug_assertions = true\nbounds_checks = false\n",
    );
    let out =
        run_built(&ws, BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() });
    assert!(out.stdout.contains("app: debug_assertions false development false\n"), "{out:?}");
    assert!(out.stdout.contains("geo: debug_assertions true development false\n"), "{out:?}");
    assert!(!out.stderr.contains("still allocated"), "{out:?}");
}

const SUM: &str = r#"
fn sum(n: i64) -> i64 {
    let mut total = 0;
    let mut i = 0;
    while i < n {
        total = total + i * i;
        i = i + 1;
    }
    total
}

fn main() {
    let add = |a: i64| a + sum(a);
    println("{}", add(1000));
}
"#;

#[test]
fn optimize_builds_one_function_otherwise() {
    for (backend, profile, attribute) in [
        (Backend::Cranelift, BuildProfile::Dev, "#[optimize(speed)]"),
        (Backend::Cranelift, BuildProfile::Dev, "#[optimize(size)]"),
        (Backend::Cranelift, BuildProfile::Release, "#[optimize(none)]"),
        (Backend::Llvm, BuildProfile::Dev, "#[optimize(speed)]"),
        (Backend::Llvm, BuildProfile::Release, "#[optimize(none)]"),
    ] {
        if backend == Backend::Llvm && !cfg!(feature = "llvm") {
            continue;
        }
        let options = BuildOptions { backend, profile, ..BuildOptions::default() };
        let plain = Workspace::single(SUM);
        let marked = Workspace::single(&SUM.replace("fn sum", &format!("{attribute}\nfn sum")));
        let (a, b) = (run_built(&plain, options), run_built(&marked, options));
        assert_eq!(
            (a.stdout.as_str(), a.code),
            ("332834500\n", 0),
            "{backend:?} {profile:?}: {a:?}"
        );
        assert_eq!(a, b, "{backend:?} {profile:?} {attribute}");
        let code = |ws: &Workspace| {
            std::fs::read(ws.engine().build_with(options).output.unwrap()).unwrap()
        };
        assert_ne!(
            code(&plain),
            code(&marked),
            "{backend:?} {profile:?} {attribute} makes other code"
        );
    }
}

#[test]
fn cold_attribute_and_llvm_cpu_and_lto_build_and_run() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[profile.tuned]\ninherits = \"release\"\ncpu = \"native\"\nlto = true\n",
        &[
            (
                "src/main.ebe",
                r#"use helper;

#[cold]
#[inline(never)]
fn slow_path(x: i64) -> i64 {
    x * 2 + 1
}

fn main() {
    let mut sum: i64 = 0;
    for i in 0..100 {
        if i == 99 {
            sum += slow_path(i);
        } else {
            sum += helper::add(i, 1);
        }
    }
    println("{}", sum);
}
"#,
            ),
            ("src/helper/helper.ebe", "pub fn add(a: i64, b: i64) -> i64 { a + b }\n"),
        ],
    );
    let expected = "5149\n";
    let dev_out = run_built(&ws, dev(Backend::Cranelift));
    assert_eq!((dev_out.stdout.as_str(), dev_out.code), (expected, 0), "{dev_out:?}");

    if cfg!(feature = "llvm") {
        let native_lto = BuildOptions {
            backend: Backend::Llvm,
            profile: BuildProfile::Release,
            cpu: ebe_engine::TargetCpu::Native,
            lto: ebe_engine::Lto::Full,
            ..BuildOptions::default()
        };
        let out = run_built(&ws, native_lto);
        assert_eq!((out.stdout.as_str(), out.code), (expected, 0), "llvm native+lto: {out:?}");

        let tuned_profile = BuildOptions {
            backend: Backend::Llvm,
            profile: BuildProfile::Release,
            custom_profile: Some(ebe_engine::ProfileName::new("tuned").unwrap()),
            ..BuildOptions::default()
        };
        let out = run_built(&ws, tuned_profile);
        assert_eq!((out.stdout.as_str(), out.code), (expected, 0), "llvm tuned profile: {out:?}");
    }
}

/// A project that adds past the largest `i32`, in its own code or in a dependency's.
fn overflowing(profiles: &str) -> Workspace {
    Workspace::with_manifest(
        &format!(
            "[package]\nname = \"app\"\n\n[dependencies]\ngeo = {{ path = \"deps/geo\" }}\n{profiles}"
        ),
        &[
            (
                "src/main.ebe",
                r#"use geo;

fn main(args: Vec<String>) {
    // the largest number, which the compiler cannot see
    let big = i32::MAX - 3 + args[1].len() as i32;
    println("wrapping {}", big.wrapping_add(1));
    // core's own steps on the way to a result that fits must not trip the checks
    let six = args[1].len() as u32 + 3;
    println("fits {} {}", 2i8.pow(six), (0i8 - 1).rem_euclid(i8::MIN));
    if args[1].as_str() == "app" {
        println("app {}", big + 1);
    } else {
        println("geo {}", geo::next(big));
    }
}
"#,
            ),
            ("deps/geo/ebe.toml", "[package]\nname = \"geo\"\n"),
            ("deps/geo/src/geo.ebe", "pub fn next(x: i32) -> i32 {\n    x + 1\n}\n"),
        ],
    )
}

#[test]
fn overflow_checks_panic_where_the_profile_asks() {
    // the settings, and whether the project's own addition and the dependency's panic
    let cases = [
        ("", false, false),
        ("\n[profile.{}]\noverflow_checks = true\n", true, true),
        ("\n[profile.{}.package.geo]\noverflow_checks = true\n", false, true),
        (
            "\n[profile.{}]\noverflow_checks = true\n[profile.{}.package.geo]\noverflow_checks = false\n",
            true,
            false,
        ),
    ];
    // a release build inlines the dependency's function, which keeps its own setting
    for (profile, name) in [(BuildProfile::Dev, "dev"), (BuildProfile::Release, "release")] {
        for (settings, app, geo) in cases {
            let ws = overflowing(&settings.replace("{}", name));
            for backend in backends() {
                let engine = ws.engine();
                let result = engine.build_with(BuildOptions { profile, ..dev(backend) });
                let exe = result
                    .output
                    .clone()
                    .unwrap_or_else(|| panic!("{}", common::render(&ws.root, &result)));
                for (which, panics, place) in
                    [("app", app, "src/main.ebe:11"), ("geo", geo, "geo.ebe:2")]
                {
                    let run = std::process::Command::new(&exe)
                        .arg(which)
                        .env("EBE_BACKTRACE", "0")
                        .output()
                        .unwrap();
                    let (stdout, stderr) = (
                        String::from_utf8_lossy(&run.stdout),
                        String::from_utf8_lossy(&run.stderr),
                    );
                    let what = format!("{name} {backend:?} {which} {settings}: {stdout}{stderr}");
                    assert!(stdout.contains("wrapping -2147483648\nfits 64 127\n"), "{what}");
                    assert_eq!(!run.status.success(), panics, "{what}");
                    if panics {
                        assert!(stderr.contains(place), "{what}");
                        assert!(stderr.contains("integer overflow"), "{what}");
                    } else {
                        assert!(stdout.contains(&format!("{which} -2147483648\n")), "{what}");
                    }
                }
            }
        }
    }
}
