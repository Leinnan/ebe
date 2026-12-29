//! Helpers for engine integration tests: throw-away workspaces on disk.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use ebe_engine::{BuildOptions, BuildResult, Engine};

static NEXT: AtomicU32 = AtomicU32::new(0);

pub struct Workspace {
    pub root: PathBuf,
}

impl Workspace {
    pub fn new(files: &[(&str, &str)]) -> Workspace {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("ebe-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("ebe.toml"), "[package]\nname = \"app\"\n").unwrap();
        let ws = Workspace { root: dunce::canonicalize(&root).unwrap() };
        for (path, text) in files {
            ws.write(path, text);
        }
        ws
    }

    /// A workspace with its own `ebe.toml`, for dependencies and native sources.
    pub fn with_manifest(manifest: &str, files: &[(&str, &str)]) -> Workspace {
        let ws = Workspace::new(files);
        ws.write("ebe.toml", manifest);
        ws
    }

    pub fn single(main: &str) -> Workspace {
        Workspace::new(&[("src/main.ebe", main)])
    }

    pub fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    pub fn engine(&self) -> Engine {
        Engine::open(&self.root).unwrap()
    }

    /// The directory of the running compiler build in the workspace: its cache, its copy of
    /// the core library, its object files.
    pub fn own(&self) -> PathBuf {
        ebe_engine::state_dir(&self.root, &ebe_engine::build_id(&self.root))
    }

    /// Where the object files of the default build of the program go.
    pub fn objects(&self) -> PathBuf {
        self.own().join("obj").join("build")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Render diagnostics as `path:line: severity: message` lines.
pub fn render(root: &Path, result: &BuildResult) -> String {
    let mut out = String::new();
    for (path, diags) in &result.diagnostics {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        for d in diags {
            let line = text[..(d.span.0 as usize).min(text.len())].matches('\n').count() + 1;
            let rel = path.strip_prefix(root).unwrap_or(path);
            // the same on every system: Windows writes its paths with `\`
            out.push_str(&format!(
                "{}:{line}: {:?}: {}\n",
                rel.display().to_string().replace('\\', "/"),
                d.severity,
                d.message
            ));
            for (span, note) in &d.notes {
                let line = text[..(span.0 as usize).min(text.len())].matches('\n').count() + 1;
                out.push_str(&format!("  note at line {line}: {note}\n"));
            }
        }
    }
    if let Some(e) = &result.error {
        out.push_str(&format!("error: {e}\n"));
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// Build the program in `main` and run it.
pub fn run(main: &str) -> Output {
    let ws = Workspace::single(main);
    run_workspace(&ws)
}

pub fn run_workspace(ws: &Workspace) -> Output {
    run_workspace_with(ws, &[], "")
}

/// Build the program in `main` and run it with command-line arguments and standard input.
pub fn run_with(main: &str, args: &[&str], stdin: &str) -> Output {
    let ws = Workspace::single(main);
    run_workspace_with(&ws, args, stdin)
}

pub fn run_workspace_with(ws: &Workspace, args: &[&str], stdin: &str) -> Output {
    let engine = ws.engine();
    let baseline = run_program(ws, &engine, BuildOptions::default(), args, stdin);
    // Development builds report leaks at exit and release builds do not, so a leaking test
    // program would only fail the LLVM release comparison below; catch it on every backend.
    assert!(
        !baseline.stderr.contains("were still allocated and nothing referred to them"),
        "the test program leaks:\n{}",
        baseline.stderr
    );
    #[cfg(feature = "llvm")]
    for profile in [ebe_engine::BuildProfile::Dev, ebe_engine::BuildProfile::Release] {
        let options =
            BuildOptions { backend: ebe_engine::Backend::Llvm, profile, ..BuildOptions::default() };
        assert_eq!(run_program(ws, &engine, options, args, stdin), baseline, "{profile:?}");
    }
    baseline
}

/// Build the workspace with `options`, on one backend only, and run it.
#[allow(dead_code)]
pub fn run_built(ws: &Workspace, options: BuildOptions) -> Output {
    run_program(ws, &ws.engine(), options, &[], "")
}

fn run_program(
    ws: &Workspace,
    engine: &Engine,
    options: BuildOptions,
    args: &[&str],
    stdin: &str,
) -> Output {
    use std::io::Write;
    use std::process::Stdio;

    let result = engine.build_with(options);
    let Some(exe) = &result.output else {
        panic!("build failed:\n{}", render(&ws.root, &result));
    };
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(&ws.root)
        .env("EBE_TEST_VALUE", "from the environment")
        // the programs' expected output has no backtrace in it
        .env("EBE_BACKTRACE", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    // A program whose threads wait for each other forever would hold the tests up with it:
    // it is ended after a while, and the test fails.
    let read = |mut pipe: Box<dyn std::io::Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    };
    let stdout = read(Box::new(child.stdout.take().unwrap()));
    let stderr = read(Box::new(child.stderr.take().unwrap()));
    let deadline = std::time::Instant::now() + RUN_LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the program did not finish within {} seconds", RUN_LIMIT.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    Output {
        stdout: String::from_utf8_lossy(&stdout.join().unwrap()).to_string(),
        stderr: String::from_utf8_lossy(&stderr.join().unwrap()).to_string(),
        code: status.code().unwrap_or(-1),
    }
}

/// How long a test program may run before it is taken to hang. The engine's examples draw
/// dozens of frames on CI's software GPU, beside the other tests of their binary, and take
/// minutes there.
const RUN_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

/// Diagnostics of a program that is expected not to build.
pub fn errors(main: &str) -> String {
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_none(), "expected the build to fail");
    render(&ws.root, &result)
}

/// Every diagnostic of a program, whether or not it builds.
pub fn diagnostics(main: &str) -> String {
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let result = engine.build();
    render(&ws.root, &result)
}

/// The object files the last link of the program in `dir` took, by name: loose ones, and the
/// members of the archives the engine puts them in (an archive's members as `<archive>/<member>`).
pub fn object_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut paths: Vec<PathBuf> =
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        match path.extension().and_then(|e| e.to_str()) {
            Some("o") => out.push((name, std::fs::read(&path).unwrap())),
            Some("a") => {
                let bytes = std::fs::read(&path).unwrap();
                let archive = object::read::archive::ArchiveFile::parse(&*bytes).unwrap();
                for member in archive.members() {
                    let member = member.unwrap();
                    let member_name = String::from_utf8_lossy(member.name()).into_owned();
                    out.push((
                        format!("{name}/{member_name}"),
                        member.data(&*bytes).unwrap().to_vec(),
                    ));
                }
            }
            _ => {}
        }
    }
    out
}
