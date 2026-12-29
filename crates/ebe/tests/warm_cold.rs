//! A build that reuses what earlier ones cached makes the program that a build with empty
//! caches makes, whatever was edited between them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

/// A project that is built again and again with the same caches and daemon.
struct Warm {
    base: PathBuf,
    /// The directory of the project in `base`.
    project: &'static str,
    /// How many builds with empty caches it was compared with.
    cold: u32,
}

impl Warm {
    fn new(name: &str, project: &'static str, files: &[(&str, &str)]) -> Warm {
        let base = std::env::temp_dir().join(format!("ebe-warm-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let warm = Warm { base: dunce::canonicalize(&base).unwrap(), project, cold: 0 };
        for (path, text) in files {
            warm.write(path, text);
        }
        warm
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.base.join("sources").join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    /// Replace `from`, which the file has once.
    fn edit(&self, path: &str, from: &str, to: &str) {
        let text = std::fs::read_to_string(self.base.join("sources").join(path)).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{path}: {from}");
        self.write(path, &text.replace(from, to));
    }

    fn root(&self) -> PathBuf {
        self.base.join("sources").join(self.project)
    }

    /// What `ebe run` prints and says in the project, with its caches as they are.
    fn run(&self) -> String {
        run_in(&self.root(), &self.base.join("home"))
    }

    /// What a copy of the sources prints with nothing cached anywhere.
    fn run_cold(&mut self) -> String {
        self.cold += 1;
        let fresh = self.base.join(format!("cold-{}", self.cold));
        copy_sources(&self.base.join("sources"), &fresh.join("sources"));
        let root = fresh.join("sources").join(self.project);
        let out = run_in(&root, &fresh.join("home"));
        stop_daemon(&root, &fresh.join("home"));
        out.replace(&fresh.display().to_string(), &self.base.display().to_string())
    }

    /// Check that the warm build is the cold one, both with the project's own cache and
    /// with the cache that all projects share alone. Returns what they print.
    #[track_caller]
    fn same_as_cold(&mut self, after: &str) -> String {
        let warm = self.run();
        let cold = self.run_cold();
        assert_eq!(warm, cold, "after {after}: the warm build differs from a cold one");
        stop_daemon(&self.root(), &self.base.join("home"));
        std::fs::remove_dir_all(self.root().join(".ebe")).unwrap();
        assert_eq!(self.run(), cold, "after {after}: a build from the shared cache differs");
        cold
    }
}

impl Drop for Warm {
    fn drop(&mut self) {
        stop_daemon(&self.root(), &self.base.join("home"));
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn command(root: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(EBE)
        .args(args)
        .current_dir(root)
        .env("EBE_HOME", home)
        .env_remove("EBE_CACHE_DIR")
        .env_remove("EBE_SHARED_CACHE")
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .output()
        .unwrap()
}

fn run_in(root: &Path, home: &Path) -> String {
    let out = command(root, home, &["run"]);
    format!(
        "{}{}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn stop_daemon(root: &Path, home: &Path) {
    command(root, home, &["daemon", "stop"]);
}

fn copy_sources(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == ".ebe" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_sources(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

const MANIFEST: &str = "[package]\nname = \"app\"\n\n[features]\ndefault = []\nextra = []\n\n[dependencies]\nnumbers = { path = \"../numbers\" }\n";

const NUMBERS: &str = r#"pub const fn three() -> usize {
    3
}

pub const fn twice(x: i32) -> i32 {
    inner(x)
}

const fn inner(x: i32) -> i32 {
    x * 2
}

pub const LEN: usize = three();

pub const PICK: i32 = twice(10);

#[inline]
pub fn shifted(x: i32) -> i32 {
    x + 1
}

pub struct Pair {
    pub a: i64,
}
"#;

const MAIN: &str = r#"use numbers::{LEN, PICK, Pair, shifted, three, twice};

const OWN: usize = three();
const SIZE: usize = size_of::<Pair>();
static TEXT: str = include_str("data.txt");
static STARTS: i32 = twice(5);

trait Doubled {
    const VALUE: i32 = twice(6);
}

struct Unit;

impl Doubled for Unit {}

struct Holder<T> {
    value: T,
}

impl<T> Holder<T> {
    const VALUE: i32 = twice(7);
}

struct Sized {
    bytes: [u8; SIZE],
}

#[reflect]
struct Described {
    first: i32,
}

#[cfg(feature = "extra")]
const EXTRA: i32 = 1;

#[cfg(not(feature = "extra"))]
const EXTRA: i32 = 0;

fn in_block<T>() -> i32 {
    const_assert(twice(1) < 1000, "too much");
    const { twice(3) }
}

fn main() {
    let a = [0; LEN];
    let b = [0; OWN];
    let s = Sized { bytes: [0; SIZE] };
    println("lengths {} {} {}", a.len(), b.len(), s.bytes.len());
    println("consts {} {} {}", PICK, STARTS, in_block::<i32>());
    println("impls {} {}", Unit::VALUE, Holder::<i32>::VALUE);
    println("other {} {} {}", shifted(1), TEXT, EXTRA);
    for field in type_info::<Described>().fields {
        println("field {}", field.name);
    }
    match 20 {
        PICK => println("picked"),
        _ => println("not picked"),
    }
}
"#;

#[test]
fn edits_to_what_runs_while_compiling_reach_every_cache() {
    let mut warm = Warm::new(
        "comptime",
        "app",
        &[
            ("numbers/ebe.toml", "[package]\nname = \"numbers\"\n"),
            ("numbers/src/lib.ebe", NUMBERS),
            ("app/ebe.toml", MANIFEST),
            ("app/src/main.ebe", MAIN),
            ("app/src/data.txt", "one"),
        ],
    );
    let first = warm.same_as_cold("nothing");
    assert!(
        first.contains(
            "lengths 3 3 8\nconsts 20 10 6\nimpls 12 14\nother 2 one 0\nfield first\npicked\n"
        ),
        "{first}"
    );

    warm.edit("numbers/src/lib.ebe", "    3\n", "    5\n");
    let out = warm.same_as_cold("the body of a `const fn` of a dependency");
    assert!(out.contains("lengths 5 5 8"), "{out}");

    warm.edit("numbers/src/lib.ebe", "x * 2", "x * 100");
    let out = warm.same_as_cold("a `const fn` that another one calls");
    assert!(out.contains("consts 1000 500 300\nimpls 600 700"), "{out}");
    assert!(out.contains("not picked"), "{out}");

    warm.edit("numbers/src/lib.ebe", "    inner(x)\n", "    inner(x) * 20\n");
    let out = warm.same_as_cold("a change that fails a `const_assert`");
    assert!(out.contains("const_assert failed: too much"), "{out}");

    warm.edit("numbers/src/lib.ebe", "    inner(x) * 20\n", "    inner(x) + 1\n");
    warm.same_as_cold("the fix of it");

    warm.edit("numbers/src/lib.ebe", "    x + 1\n", "    x + 40\n");
    let out = warm.same_as_cold("an `#[inline]` body of a dependency");
    assert!(out.contains("other 41 one 0"), "{out}");

    warm.edit("numbers/src/lib.ebe", "    pub a: i64,\n", "    pub a: i64,\n    pub b: i64,\n");
    let out = warm.same_as_cold("the layout of a type whose size is an array length");
    assert!(out.contains("lengths 5 5 16"), "{out}");

    warm.write("app/src/data.txt", "two");
    let out = warm.same_as_cold("an included file");
    assert!(out.contains("other 41 two 0"), "{out}");

    warm.edit("app/src/main.ebe", "    first: i32,\n", "    first: i32,\n    second: i32,\n");
    let out = warm.same_as_cold("the fields of a described type");
    assert!(out.contains("field second"), "{out}");

    warm.edit("app/ebe.toml", "default = []", "default = [\"extra\"]");
    let out = warm.same_as_cold("a feature that `#[cfg]` reads");
    assert!(out.contains("other 41 two 1"), "{out}");
}

/// The length of an array is a `const fn` call in the program's own file, which was once
/// taken for zero.
#[test]
fn a_length_from_a_const_fn_follows_its_body() {
    let program = r#"const fn three() -> usize {
    3
}

const LEN: usize = three();

fn main() {
    let a: [i32; LEN] = [1; LEN];
    println("length {} of {}", a.len(), LEN);
}
"#;
    let mut warm = Warm::new(
        "length",
        "app",
        &[("app/ebe.toml", "[package]\nname = \"app\"\n"), ("app/src/main.ebe", program)],
    );
    assert!(warm.same_as_cold("nothing").contains("length 3 of 3"));
    warm.edit("app/src/main.ebe", "    3\n", "    5\n");
    let out = warm.same_as_cold("the body of the `const fn`");
    assert!(out.contains("length 5 of 5"), "{out}");
}

/// The type behind `impl Trait` comes from a body, and callers in other packages are built
/// for it.
#[test]
fn a_hidden_type_follows_the_body_that_chooses_it() {
    let lib = r#"pub struct Loud {
    pub level: i64,
}

impl Fmt for Loud {
    fn fmt(&self, out: &mut String) {
        out.push_str("loud");
    }
}

impl Fmt for Word {
    fn fmt(&self, out: &mut String) {
        out.push_str(self.text);
    }
}

pub struct Word {
    pub text: str,
}

pub fn make() -> impl Fmt {
    Loud { level: 1 }
}

pub fn wrapped() -> impl Fmt {
    make()
}
"#;
    let main = "use numbers::{make, wrapped};\n\nfn size<T>(_x: T) -> usize {\n    size_of::<T>()\n}\n\nfn main() {\n    let made = make();\n    \
                println(\"{} {} {}\", made, wrapped(), size(wrapped()));\n}\n";
    let mut warm = Warm::new(
        "hidden",
        "app",
        &[
            ("numbers/ebe.toml", "[package]\nname = \"numbers\"\n"),
            ("numbers/src/lib.ebe", lib),
            (
                "app/ebe.toml",
                "[package]\nname = \"app\"\n\n[dependencies]\nnumbers = { path = \"../numbers\" }\n",
            ),
            ("app/src/main.ebe", main),
        ],
    );
    let out = warm.same_as_cold("nothing");
    assert!(out.contains("loud loud 8"), "{out}");

    warm.edit("numbers/src/lib.ebe", "level: 1 }", "level: 2 }");
    assert!(warm.same_as_cold("a body that keeps its type").contains("loud loud 8"));

    warm.edit("numbers/src/lib.ebe", "Loud { level: 2 }", "Word { text: \"word\" }");
    let out = warm.same_as_cold("a body that changes its type");
    assert!(out.contains("word word 16"), "{out}");

    warm.edit("numbers/src/lib.ebe", "Word { text: \"word\" }", "1 + true");
    let out = warm.same_as_cold("a body that no longer says what it returns");
    assert!(out.contains("error"), "{out}");

    warm.edit("numbers/src/lib.ebe", "1 + true", "Loud { level: 3 }");
    assert!(warm.same_as_cold("the fix of it").contains("loud loud 8"));
}

const SHAPES: &str = r#"pub struct Point {
    pub x: i32,
}

impl Point {
    pub fn doubled(&self) -> i32 {
        self.x * 2
    }
}

pub trait Name {
    fn name(&self) -> str;
}

impl Name for Point {
    fn name(&self) -> str {
        "point"
    }
}

pub fn origin() -> Point {
    Point { x: 0 }
}

#[cfg(feature = "extra")]
pub fn extra() -> i32 {
    7
}
"#;

const USER: &str = r#"use shapes::{extra, origin, Name};
use core::env;

fn main() {
    let p = origin();
    println("{} {} {} {}", p.x, p.doubled(), p.name(), extra());
    println("{} {} {}", env::var("NONE").is_some(), core::env::var("NONE").is_some(), set());
}
"#;

const HELPER: &str = "use core::time;\n\npub fn set() -> bool {\n    time::Instant::now().elapsed().as_secs() > 100 || core::shell::quote(\"a\").len() > 9\n}\n";

const SHAPES_MANIFEST: &str =
    "[package]\nname = \"shapes\"\n\n[features]\ndefault = []\nextra = []\n";

const USER_MANIFEST: &str = "[package]\nname = \"app\"\n\n[dependencies]\nshapes = { path = \"../shapes\", features = [\"extra\"] }\n";

/// Errors are part of what a build says, so an edit that takes away what the program names
/// has to be rejected by a warm build in the words of a cold one. The daemon once kept each
/// package of `core` that it had loaded, and accepted a path to it after its `use` was gone.
#[test]
fn what_an_edit_takes_away_is_missed_by_every_cache() {
    let helper = HELPER.replace("use core::time;\n", "use core::time;\nuse core::shell;\n");
    let mut warm = Warm::new(
        "removed",
        "app",
        &[
            ("shapes/ebe.toml", SHAPES_MANIFEST),
            ("shapes/src/lib.ebe", SHAPES),
            ("app/ebe.toml", USER_MANIFEST),
            ("app/src/main.ebe", USER),
            ("app/src/helper.ebe", &helper),
        ],
    );
    let accepted = "0 0 point 7\nfalse false false\n";
    let first = warm.same_as_cold("nothing");
    assert!(first.contains(accepted), "{first}");

    // each edit is taken back, so that the next one starts from a program that builds
    let edits = [
        ("a `use` that a full path relied on", "app/src/main.ebe", "use core::env;\n", ""),
        (
            "a `use` that only another file relied on",
            "app/src/helper.ebe",
            "use core::shell;\n",
            "",
        ),
        ("a `use` that a short name relied on", "app/src/helper.ebe", "use core::time;\n", ""),
        (
            "`pub` on a function of another package",
            "shapes/src/lib.ebe",
            "pub fn origin",
            "fn origin",
        ),
        ("`pub` on a field", "shapes/src/lib.ebe", "    pub x: i32,", "    x: i32,"),
        ("`pub` on a method", "shapes/src/lib.ebe", "pub fn doubled", "fn doubled"),
        (
            "a trait impl",
            "shapes/src/lib.ebe",
            "impl Name for Point {\n    fn name(&self) -> str {\n        \"point\"\n    }\n}\n",
            "",
        ),
        ("a feature that `#[cfg]` reads", "app/ebe.toml", ", features = [\"extra\"]", ""),
        (
            "a dependency",
            "app/ebe.toml",
            "shapes = { path = \"../shapes\", features = [\"extra\"] }\n",
            "",
        ),
    ];
    for (what, path, from, to) in edits {
        let before = std::fs::read_to_string(warm.base.join("sources").join(path)).unwrap();
        warm.edit(path, from, to);
        let out = warm.same_as_cold(&format!("removing {what}"));
        assert!(out.contains("error"), "removing {what} is accepted: {out}");
        warm.write(path, &before);
        let out = warm.same_as_cold(&format!("putting {what} back"));
        assert!(out.contains(accepted), "{out}");
    }
}

/// `ebe test` loads `core::testing`, which the program here does not import.
#[test]
fn what_a_test_run_loads_is_not_imported_by_the_program() {
    let program = "fn main() {\n    println(\"ran\");\n}\n";
    let mut warm = Warm::new(
        "loaded",
        "app",
        &[("app/ebe.toml", "[package]\nname = \"app\"\n"), ("app/src/main.ebe", program)],
    );
    assert!(warm.same_as_cold("nothing").contains("ran"));
    let tested = command(&warm.root(), &warm.base.join("home"), &["test"]);
    assert!(tested.status.success(), "{}", String::from_utf8_lossy(&tested.stderr));
    warm.edit(
        "app/src/main.ebe",
        "    println(\"ran\");",
        "    let t: Option<core::testing::Test> = None;\n    println(\"{}\", t.is_some());",
    );
    let out = warm.same_as_cold("a path to a package that only the tests loaded");
    assert!(out.contains("package `core::testing` is not imported"), "{out}");
}
