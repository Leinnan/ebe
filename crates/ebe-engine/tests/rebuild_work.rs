//! How much work each kind of edit costs, counted rather than timed: what is parsed,
//! checked, planned, compiled and linked again. Times vary from machine to machine; these
//! counts do not, so a change that makes an edit cost more than it should fails here.

mod common;

use common::Workspace;
use ebe_engine::{Counters, Engine};

const PACKAGES: usize = 8;

/// A package every other one imports, `PACKAGES` packages of two files that use it and a
/// generic type, and a `main` that calls them all.
fn project() -> Workspace {
    let mut files: Vec<(String, String)> = vec![(
        "src/shared/shared.ebe".to_string(),
        "// edit:api\npub fn twice(v: i64) -> i64 { v * 2 }\n\npub struct Pair<T> { pub a: T, pub b: T }\n\npub fn swap<T>(p: Pair<T>) -> Pair<T> {\n    let Pair { a, b } = p;\n    Pair { a: b, b: a }\n}\n".to_string(),
    )];
    let mut main = String::new();
    for n in 0..PACKAGES {
        main.push_str(&format!("use part{n};\n"));
        files.push((
            format!("src/part{n}/first.ebe"),
            format!("use shared;\n\npub fn value(seed: i64) -> i64 {{\n    let p = shared::swap(shared::Pair {{ a: seed, b: {n} }});\n    shared::twice(p.a) + helper(p.b) + 0 // edit:body\n}}\n"),
        ));
        files.push((
            format!("src/part{n}/second.ebe"),
            format!("fn helper(v: i64) -> i64 {{ v + {n} }}\n"),
        ));
    }
    main.push_str("\nfn main() {\n    let mut total: i64 = 0;\n");
    for n in 0..PACKAGES {
        main.push_str(&format!("    total = total + part{n}::value({n});\n"));
    }
    main.push_str("    println(\"{}\", total);\n}\n");
    files.push(("src/main.ebe".to_string(), main));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    Workspace::new(&files)
}

/// Build after `edit`, and say what it cost and what the program printed.
fn rebuild(ws: &Workspace, engine: &Engine, edit: impl FnOnce()) -> (Counters, String) {
    edit();
    engine.reset_counters();
    let result = engine.build();
    let output =
        result.output.clone().unwrap_or_else(|| panic!("{}", common::render(&ws.root, &result)));
    let counters = engine.counters();
    let run = std::process::Command::new(output).output().unwrap();
    (counters, String::from_utf8_lossy(&run.stdout).into_owned())
}

fn edit(ws: &Workspace, path: &str, from: &str, to: &str) {
    let text = std::fs::read_to_string(ws.path(path)).unwrap();
    assert!(text.contains(from), "{path} has no `{from}`");
    ws.write(path, &text.replacen(from, to, 1));
}

#[test]
fn each_kind_of_edit_costs_what_it_should() {
    let ws = project();
    let engine = ws.engine();
    let (_, first) = rebuild(&ws, &engine, || {});

    // nothing changed: nothing is done
    let (c, out) = rebuild(&ws, &engine, || {});
    assert_eq!(out, first);
    assert_eq!(
        (c.parse, c.checked, c.plans, c.objects, c.instances, c.links),
        (0, 0, 0, 0, 0, 0),
        "no-op: {c:?}"
    );

    // a number inside one function: that file, its object and the link (no package scope rebuilt)
    let (c, out) = rebuild(&ws, &engine, || {
        edit(&ws, "src/part3/first.ebe", "+ 0 // edit:body", "+ 1 // edit:body")
    });
    assert_ne!(out, first);
    assert_eq!(
        (c.parse, c.packages, c.checked, c.objects, c.instances, c.links),
        (1, 0, 1, 1, 0, 1),
        "body edit: {c:?}"
    );

    // a function nobody calls, added at the top of the package everyone imports: only
    // that package's scope and file are rebuilt, not the packages that import it
    let (c, _) = rebuild(&ws, &engine, || {
        edit(
            &ws,
            "src/shared/shared.ebe",
            "// edit:api\n",
            "// edit:api\npub fn unused() -> i64 { 7 }\n",
        )
    });
    assert_eq!((c.packages, c.checked, c.objects, c.links), (1, 1, 1, 1), "interface edit: {c:?}");
    assert!(c.instances <= 1, "interface edit: {c:?}");

    // the body of a generic function: the instances made from it (in one shard), not the files that use it
    let (c, out) = rebuild(&ws, &engine, || {
        edit(&ws, "src/shared/shared.ebe", "Pair { a: b, b: a }", "Pair { a, b }")
    });
    assert_ne!(out, first);
    assert_eq!((c.parse, c.checked, c.links), (1, 1, 1), "generic body edit: {c:?}");
    assert!(c.objects <= 1 && c.instances == 1, "generic body edit: {c:?}");
    let last = out;
    drop(engine);

    // a daemon that starts again on an unchanged project neither decodes nor plans anything
    let engine = ws.engine();
    let (c, out) = rebuild(&ws, &engine, || {});
    assert_eq!(out, last);
    assert_eq!(
        (c.parse, c.checked, c.plans, c.links, c.disk_hits),
        (0, 0, 0, 0, 0),
        "restart: {c:?}"
    );
}

/// A project with one dependency, and its manifest with `profiles` added.
fn with_dependency(profiles: &str) -> (Workspace, String) {
    let manifest = |profiles: &str| {
        format!(
            "[package]\nname = \"app\"\n\n[dependencies]\ngeo = {{ path = \"deps/geo\" }}\n{profiles}"
        )
    };
    let ws = Workspace::with_manifest(
        &manifest(profiles),
        &[
            (
                "src/main.ebe",
                "use geo;\n\nfn main() {\n    println(\"{}\", geo::sum(10) + helper());\n}\n",
            ),
            ("src/helper.ebe", "fn helper() -> i64 { 1 }\n"),
            ("deps/geo/ebe.toml", "[package]\nname = \"geo\"\n"),
            (
                "deps/geo/src/geo.ebe",
                "pub fn sum(n: i64) -> i64 {\n    let mut total = 0;\n    let mut i = 0;\n    while i < n {\n        total = total + i;\n        i = i + 1;\n    }\n    total\n}\n",
            ),
        ],
    );
    (ws, manifest(""))
}

#[test]
fn building_a_package_otherwise_recompiles_only_its_objects() {
    let (ws, plain) = with_dependency("");
    let engine = ws.engine();
    let (_, first) = rebuild(&ws, &engine, || {});
    assert_eq!(first, "46\n");

    let (c, out) = rebuild(&ws, &engine, || {
        ws.write("ebe.toml", &format!("{plain}\n[profile.dev.package.geo]\nopt = \"speed\"\n"))
    });
    assert_eq!(out, first);
    assert_eq!(
        (c.parse, c.objects, c.instances, c.links),
        (0, 1, 0, 1),
        "geo built for speed: {c:?}"
    );

    // a profile's own settings are every package's, but `"*"` covers all but the project's
    // own code; geo's object as it first was comes from the cache
    let (c, out) = rebuild(&ws, &engine, || {
        ws.write("ebe.toml", &format!("{plain}\n[profile.dev]\nopt = \"size\"\n[profile.dev.package.\"*\"]\nopt = \"none\"\n"))
    });
    assert_eq!(out, first);
    assert_eq!((c.objects, c.links), (2, 1), "the project's own code built for size: {c:?}");
    // `main`'s unit, and a shard with code the compiler made for the project's
    assert!((1..=2).contains(&c.instances), "the project's own code built for size: {c:?}");

    // back as it was: every object is in the cache
    let (c, out) = rebuild(&ws, &engine, || ws.write("ebe.toml", &plain));
    assert_eq!(out, first);
    assert_eq!((c.objects, c.instances), (0, 0), "back to the defaults: {c:?}");
}

#[test]
fn a_profile_of_the_projects_own_builds_apart() {
    let (ws, _) = with_dependency("\n[profile.fast]\ninherits = \"dev\"\nopt = \"speed\"\n");
    let engine = ws.engine();
    let dev = engine.build();
    let options = ebe_engine::BuildOptions {
        custom_profile: Some(ebe_engine::ProfileName::new("fast").unwrap()),
        ..Default::default()
    };
    let fast = engine.build_with(options);
    let (dev, fast) = (dev.output.unwrap(), fast.output.unwrap());
    assert_ne!(dev, fast);
    assert!(fast.components().any(|c| c.as_os_str() == "fast"), "{}", fast.display());
    for program in [&dev, &fast] {
        let run = std::process::Command::new(program).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), "46\n");
    }
    assert_ne!(std::fs::read(&dev).unwrap(), std::fs::read(&fast).unwrap());
    // switching back to dev rebuilds nothing
    engine.reset_counters();
    engine.build();
    let c = engine.counters();
    assert_eq!((c.objects, c.instances), (0, 0), "dev again: {c:?}");
}

#[test]
fn a_mistake_in_a_profile_is_reported_on_the_manifest() {
    let (ws, _) = with_dependency(
        "\n[profile.dev.package.goe]\nopt = \"speed\"\n[profile.odd]\nopt = \"none\"\n",
    );
    let result = ws.engine().build();
    let shown = common::render(&ws.root, &result);
    assert!(shown.contains("`goe` is not a dependency"), "{shown}");
    assert!(shown.contains("`[profile.odd]` must say what it inherits from"), "{shown}");
}
