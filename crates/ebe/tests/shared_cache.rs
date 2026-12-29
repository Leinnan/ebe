//! The machine-wide cache (`crates/ebe-cache/src/shared.rs`): a second project with the
//! same packages in another place takes what the first one built, and `ebe cache` keeps it
//! under its size. Every test has a cache directory of its own; the rest of the suite runs
//! with the cache off (`.cargo/config.toml`).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Scratch {
    base: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let base = std::env::temp_dir().join(format!("ebe-shared-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        Scratch { base: dunce::canonicalize(&base).unwrap() }
    }

    fn cache(&self) -> PathBuf {
        self.base.join("machine-cache")
    }

    /// A project with a dependency of its own that has C code, at `name`.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.base.join(name);
        let write = |path: &str, text: &str| {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        };
        write(
            "ebe.toml",
            "[package]\nname = \"demo\"\n\n[dependencies]\nfast = { path = \"deps/fast\" }\n",
        );
        write(
            "deps/fast/ebe.toml",
            "[package]\nname = \"fast\"\n\n[native]\nsources = [\"native/fast.c\"]\ninclude = [\"native\"]\n",
        );
        write("deps/fast/native/fast.h", "#define FAST_SCALE 2\n");
        write(
            "deps/fast/native/fast.c",
            "#include \"fast.h\"\nint fast_twice(int x) { return x * FAST_SCALE; }\n",
        );
        write(
            "deps/fast/src/fast.ebe",
            "extern \"C\" {\n    fn fast_twice(x: i32) -> i32;\n}\n\npub fn twice(x: i32) -> i32 {\n    unchecked { fast_twice(x) }\n}\n",
        );
        write(
            "src/main.ebe",
            "use fast;\n\nfn main() {\n    let v: Vec<i32> = Vec::new();\n    println(\"{} {}\", fast::twice(21), v.len());\n}\n",
        );
        root
    }

    fn ebe(&self, root: &Path, shared: bool, args: &[&str]) -> Output {
        Command::new(EBE)
            .args(args)
            .current_dir(root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .env("EBE_SHARED_CACHE", if shared { "1" } else { "0" })
            .env("EBE_CACHE_DIR", self.cache())
            .env_remove("EBE_CACHE_SIZE")
            .output()
            .unwrap()
    }
}

impl Scratch {
    /// Waits until what the project's builds put in the cache is written: the daemon writes in
    /// the background and finishes when it stops, so a build that starts at once in another
    /// project, as on a slow machine, would find nothing yet.
    fn finish_writing(&self, root: &Path) {
        let out = self.ebe(root, true, &["daemon", "stop", "--all"]);
        assert!(out.status.success(), "{}", stderr(&out));
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Ok(entries) = std::fs::read_dir(&self.base) {
            for entry in entries.flatten() {
                if entry.path().join("ebe.toml").is_file() {
                    let _ = Command::new(EBE)
                        .args(["daemon", "stop", "--all"])
                        .current_dir(entry.path())
                        .output();
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// What `--timings` counted of objects compiled.
fn objects_compiled(out: &Output) -> u32 {
    let text = stderr(out);
    let counts = text
        .lines()
        .find(|l| l.starts_with("stage counts:"))
        .unwrap_or_else(|| panic!("no counts in {text}"));
    let objects = counts.split_whitespace().find_map(|w| w.strip_prefix("objects=")).unwrap();
    objects.parse().unwrap()
}

#[test]
fn a_second_project_takes_what_the_first_built() {
    let s = Scratch::new("second");
    let one = s.project("one");
    let out = s.ebe(&one, true, &["build", "--timings"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("compiled native library `fast` (1 file)"), "{}", stderr(&out));
    let first_objects = objects_compiled(&out);
    let out = s.ebe(&one, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));
    s.finish_writing(&one);

    // the same packages in another place: no C is compiled, nor the core library's code
    let two = s.project("elsewhere/two");
    let out = s.ebe(&two, true, &["build", "--timings"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("took native library `fast` from the machine-wide cache"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("compiled native library"), "{}", stderr(&out));
    let second_objects = objects_compiled(&out);
    // what is left are the files in the project's directory, its own and its dependency's,
    // whose debug information names that directory; nothing is checked again
    assert!(
        second_objects <= 2 && second_objects < first_objects,
        "{first_objects} then {second_objects}:\n{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("checked=0 "), "{}", stderr(&out));
    let out = s.ebe(&two, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));

    // so too in a release build, whose units take in functions of other files
    let out = s.ebe(&one, true, &["build", "--release", "--timings"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let first_objects = objects_compiled(&out);
    s.finish_writing(&one);
    let out = s.ebe(&two, true, &["build", "--release", "--timings"]);
    let second_objects = objects_compiled(&out);
    assert!(
        second_objects <= 2 && second_objects < first_objects,
        "release: {first_objects} then {second_objects}:\n{}",
        stderr(&out)
    );

    // a header that differs is another archive, and the program sees it
    std::fs::write(two.join("deps/fast/native/fast.h"), "#define FAST_SCALE 3\n").unwrap();
    let out = s.ebe(&two, true, &["run"]);
    assert_eq!(stdout(&out), "63 0\n", "{}", stderr(&out));
    assert!(stderr(&out).contains("compiled native library `fast` (1 file)"), "{}", stderr(&out));

    // with the cache off nothing is taken from it
    let three = s.project("three");
    let out = s.ebe(&three, false, &["build"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("compiled native library `fast` (1 file)"), "{}", stderr(&out));
}

/// Two projects with the same source share what was checked, and each has its own
/// included file.
#[test]
fn a_project_never_gets_another_projects_included_file() {
    let s = Scratch::new("include");
    let project = |name: &str, data: Option<&str>| {
        let root = s.base.join(name);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("ebe.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(root.join("src/main.ebe"), "static DATA: str = include_str(\"data.txt\");\n\nfn main() {\n    print(\"{}\", DATA);\n}\n").unwrap();
        if let Some(data) = data {
            std::fs::write(root.join("src/data.txt"), data).unwrap();
        }
        root
    };
    let one = project("one", Some("from one\n"));
    let out = s.ebe(&one, true, &["run"]);
    assert_eq!(stdout(&out), "from one\n", "{}", stderr(&out));
    s.finish_writing(&one);

    // the first project is still there, and its file still holds what it held
    let two = project("two", Some("from two\n"));
    let out = s.ebe(&two, true, &["run"]);
    assert_eq!(stdout(&out), "from two\n", "{}", stderr(&out));

    // and without the file it is missing, whatever the others have
    let three = project("three", None);
    let out = s.ebe(&three, true, &["build"]);
    assert!(!out.status.success());
    let said = format!("{}{}", stdout(&out), stderr(&out));
    assert!(said.contains("cannot find `data.txt` to include"), "{said}");
}

#[test]
fn the_cache_is_kept_under_its_size_and_cleaned() {
    let s = Scratch::new("trim");
    let one = s.project("one");
    let out = s.ebe(&one, true, &["build"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // the daemon writes in the background; it has written when it stops
    let _ = Command::new(EBE)
        .args(["daemon", "stop"])
        .current_dir(&one)
        .env("EBE_CACHE_DIR", s.cache())
        .output();

    let cache = |args: &[&str], size: Option<&str>| {
        let mut command = Command::new(EBE);
        command.arg("cache").args(args).env("EBE_CACHE_DIR", s.cache()).current_dir(&s.base);
        match size {
            Some(size) => command.env("EBE_CACHE_SIZE", size),
            None => command.env_remove("EBE_CACHE_SIZE"),
        };
        command.output().unwrap()
    };
    let out = cache(&["dir"], None);
    assert_eq!(stdout(&out).trim(), s.cache().to_string_lossy());
    let out = cache(&["stats"], None);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("native"), "{}", stdout(&out));
    assert!(stdout(&out).contains("compiler-"), "{}", stdout(&out));

    let out = cache(&["trim"], Some("1K"));
    assert!(out.status.success(), "{}", stderr(&out));
    let left: f64 = stdout(&out)
        .split("; ")
        .nth(1)
        .and_then(|t| t.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert!(left < 0.000_001, "{}", stdout(&out));
    // the project's own cache still has everything
    let out = s.ebe(&one, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));

    let out = cache(&["clean"], None);
    assert!(out.status.success(), "{}", stderr(&out));
    // a new project builds everything again, and fills the cache again
    let two = s.project("two");
    let out = s.ebe(&two, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));
    assert!(stderr(&out).contains("compiled native library `fast` (1 file)"), "{}", stderr(&out));
}

/// Where the compiler that built `root` wrote out the core library, in the scratch cache.
fn core_copy(s: &Scratch) -> PathBuf {
    let layout = s.cache().join("v1");
    let mut copies: Vec<PathBuf> = std::fs::read_dir(&layout)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("compiler-"))
        .map(|e| e.path().join("core"))
        .filter(|core| core.is_dir())
        .collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    copies.remove(0)
}

/// Write over a file of the core library's copy, as an editor that went to a definition
/// there and was told to save does.
fn edit(path: &Path, change: impl FnOnce(String) -> String) {
    let text = change(std::fs::read_to_string(path).unwrap());
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions).unwrap();
    std::fs::write(path, text).unwrap();
}

/// The core library every project of a compiler reads is the one that compiler has built
/// in: an edit of the copy in the machine-wide cache was compiled into every program from
/// then on, and neither `ebe clean` nor `ebe cache clean` undid it.
#[test]
fn an_edited_copy_of_the_core_library_is_written_anew() {
    let s = Scratch::new("core-edit");
    let one = s.project("one");
    let out = s.ebe(&one, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));
    s.finish_writing(&one);
    let core = core_copy(&s);
    let vec = core.join("vec.ebe");
    let original = std::fs::read_to_string(&vec).unwrap();
    assert!(
        std::fs::metadata(&vec).unwrap().permissions().readonly(),
        "the core library's files are read-only"
    );
    assert!(std::fs::metadata(core.join("fs").join("fs.ebe")).unwrap().permissions().readonly());

    // an edit that still compiles and changes what programs do
    let longer = |text: String| {
        let crlf = text.contains("\r\n");
        let text = text.replace("\r\n", "\n");
        assert!(
            text.contains("pub fn len(&self) -> usize {\n        self.len\n"),
            "vec.ebe changed: adapt this test"
        );
        let edited = text.replace(
            "pub fn len(&self) -> usize {\n        self.len\n",
            "pub fn len(&self) -> usize {\n        self.len + 40\n",
        );
        if crlf { edited.replace('\n', "\r\n") } else { edited }
    };
    edit(&vec, longer);
    let out = s.ebe(&one, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(&vec).unwrap(), original);
    assert!(std::fs::metadata(&vec).unwrap().permissions().readonly());
    s.finish_writing(&one);

    // one that does not, with a file cut short, one removed and one put beside them
    edit(&vec, |text| {
        text.replace("pub fn push(&mut self, value: T)", "pub fn push_renamed(&mut self, value: T)")
    });
    edit(&core.join("option.ebe"), |_| String::new());
    std::fs::remove_file(core.join("string.ebe")).unwrap();
    std::fs::write(core.join("stray.ebe"), "fn broken( {\n").unwrap();
    let out = s.ebe(&one, true, &["check"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert_eq!(std::fs::read_to_string(&vec).unwrap(), original);
    assert!(core.join("string.ebe").is_file() && !core.join("stray.ebe").exists());
    // another project of the same compiler is as well off
    let two = s.project("two");
    let out = s.ebe(&two, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));
    s.finish_writing(&one);
    s.finish_writing(&two);

    // `ebe cache clean` keeps the copy, which running daemons read, and drops the record
    // of its files being as they were written: the next start compares every one of them
    edit(&vec, longer);
    let out = Command::new(EBE)
        .args(["cache", "clean"])
        .env("EBE_CACHE_DIR", s.cache())
        .current_dir(&s.base)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        !core.join(".ready").exists(),
        "`ebe cache clean` leaves no record of the copy being whole"
    );
    let out = s.ebe(&one, true, &["run"]);
    assert_eq!(stdout(&out), "42 0\n", "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(&vec).unwrap(), original);
    assert!(core.join(".ready").is_file());
}
