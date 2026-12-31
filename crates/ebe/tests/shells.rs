//! The C ABI and the generated Swift, Kotlin and C# bindings of `shellcore`, compiled and run
//! on this machine.
//!
//! Each test drives `examples/notes_core` against a local HTTP server and round-trips sample
//! values of the types in `shells/types`. A test whose compiler is missing passes with a note.
//! `EBE_TEST_KOTLINC` names a `kotlinc` that is not on `PATH`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// A directory of its own for this run of the tests.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ebe-shells-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// Runs `command`, which has to succeed within five minutes, and returns what it wrote.
fn run(command: &mut Command) -> String {
    let name = format!("{command:?}");
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().unwrap_or_else(|error| panic!("{name}: {error}"));
    // the pipes are read on threads, so that a full one does not stop the child
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    };
    let stdout = read(Box::new(child.stdout.take().unwrap()));
    let stderr = read(Box::new(child.stderr.take().unwrap()));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(300) {
            let _ = child.kill();
            panic!("{name} did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let out = Output { status, stdout: stdout.join().unwrap(), stderr: stderr.join().unwrap() };
    assert!(out.status.success(), "{name} failed:\n{}", said(&out));
    said(&out)
}

/// Whether `program` with `argument` runs.
#[cfg(unix)]
fn found(program: &str, argument: &str) -> bool {
    Command::new(program).arg(argument).output().is_ok_and(|out| out.status.success())
}

/// A built app and its generated bindings.
struct App {
    /// The directory of the shared library.
    #[cfg(unix)]
    build: PathBuf,
    /// The file of the shared library.
    library: PathBuf,
    /// Holds `swift`, `kotlin` and `csharp`.
    generated: PathBuf,
}

/// Builds the project in `dir`, whose library is `name`, and generates its bindings.
fn app(dir: &Path, name: &str) -> App {
    run(Command::new(EBE).arg("build").current_dir(dir));
    let generated = scratch(&format!("{name}-bindings"));
    let out = |host: &str| generated.join(host).display().to_string();
    run(Command::new(EBE)
        .args(["run", "--bin", "bindgen", "--", "--fixtures"])
        .args(["--swift", &out("swift"), "--kotlin", &out("kotlin"), "--csharp", &out("csharp")])
        .current_dir(dir));
    let build = dir.join(".ebe/build");
    let library = build.join(format!(
        "{}{name}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    assert!(library.is_file(), "{} was not built", library.display());
    App {
        #[cfg(unix)]
        build,
        library,
        generated,
    }
}

/// Copies the directory `from` to `to`.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The project in `from`, built in a new directory, so that the repository stays clean and no
/// earlier build is reused.
fn built(from: &Path, name: &str) -> App {
    let to = scratch(name);
    copy(&from.join("src"), &to.join("src"));
    let manifest = std::fs::read_to_string(from.join("ebe.toml")).unwrap();
    // the header of the library is named relative to the repository
    let manifest = manifest
        .replace("../../vendor/shellcore/native", &headers().to_string_lossy().replace('\\', "/"));
    std::fs::write(to.join("ebe.toml"), manifest).unwrap();
    app(&to, name)
}

fn notes() -> &'static App {
    static APP: OnceLock<App> = OnceLock::new();
    APP.get_or_init(|| built(&repository().join("examples/notes_core"), "notes_core"))
}

/// The app of `shells/types`.
fn types() -> &'static App {
    static APP: OnceLock<App> = OnceLock::new();
    APP.get_or_init(|| {
        built(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shells/types"), "types")
    })
}

/// The sources that a host compiler gets: the generated files of `host`, then `main`.
fn sources(app: &App, host: &str, main: &Path) -> Vec<PathBuf> {
    let dir = app.generated.join(host);
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    files.sort();
    files.push(main.to_path_buf());
    files
}

/// The `main` file of the harness of `notes_core`, or of the fixture app.
fn harness(notes: &str, types: &str) -> (PathBuf, PathBuf) {
    (
        repository().join("examples/notes_core/shells").join(notes),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shells").join(types),
    )
}

/// The base URL of a server for the harnesses: `/live` is an event stream with one event, held
/// open until the client closes it, and every other path holds `Remote body`.
fn serve() -> String {
    fn answer(mut stream: TcpStream) {
        let mut request = Vec::new();
        let mut byte = [0; 1];
        while !request.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                return;
            }
            request.push(byte[0]);
        }
        let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n";
        if request.starts_with(b"GET /live ") {
            let _ = write!(stream, "{head}Content-Type: text/event-stream\r\n\r\ndata: hello\n\n");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
            let _ = stream.read(&mut byte);
        } else {
            let body = "Remote body";
            let _ = write!(
                stream,
                "{head}Content-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || answer(stream));
        }
    });
    url
}

fn headers() -> PathBuf {
    repository().join("vendor").join("shellcore").join("native")
}

#[cfg(target_os = "macos")]
fn link_to(command: &mut Command, app: &App, linker: &str) {
    command.arg(&app.library).args([linker, "-rpath", linker]).arg(&app.build);
}

#[test]
#[cfg(unix)]
fn the_c_abi_drives_a_core_and_survives_its_panic() {
    if !found("cc", "--version") {
        eprintln!("skipped: no C compiler");
        return;
    }
    let notes = notes();
    let program = scratch("c").join("harness");
    let mut cc = Command::new("cc");
    cc.arg("-I").arg(headers());
    cc.arg(repository().join("examples/notes_core/shells/c_harness.c"));
    cc.arg(&notes.library).arg(format!("-Wl,-rpath,{}", notes.build.display()));
    run(cc.arg("-o").arg(&program));
    let out = run(&mut Command::new(program));
    assert!(out.contains("c harness ok"), "{out}");
}

#[test]
#[cfg(target_os = "macos")]
fn the_swift_bindings_compile_and_run() {
    if !found("swiftc", "--version") {
        eprintln!("skipped: no swiftc");
        return;
    }
    let (notes_main, types_main) = harness("apple/main.swift", "main.swift");
    for (app, module, main) in [(types(), "types", types_main), (notes(), "notes_core", notes_main)]
    {
        let dir = scratch(&format!("swift-{module}"));
        std::fs::copy(headers().join("shellcore.h"), dir.join("shellcore.h")).unwrap();
        let map = format!("module {module} {{\n    header \"shellcore.h\"\n    export *\n}}\n");
        std::fs::write(dir.join("module.modulemap"), map).unwrap();
        // `swiftc` takes top-level code from a file of this name only
        std::fs::copy(main, dir.join("main.swift")).unwrap();
        let program = dir.join("harness");
        let mut swiftc = Command::new("swiftc");
        swiftc.args(["-swift-version", "6", "-I"]).arg(&dir);
        swiftc.args(sources(app, "swift", &dir.join("main.swift")));
        link_to(&mut swiftc, app, "-Xlinker");
        run(swiftc.arg("-o").arg(&program));
        let out = run(Command::new(program).arg(serve()));
        let expected = if module == "types" { "swift types ok" } else { "swift harness ok" };
        assert!(out.contains(expected), "{out}");
    }
}

/// `kotlinc`, and the home of a JDK with the JNI headers.
#[cfg(unix)]
fn kotlin() -> Option<(String, PathBuf)> {
    let studio = "/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc/bin/kotlinc";
    let kotlinc = std::env::var("EBE_TEST_KOTLINC")
        .ok()
        .or_else(|| found("kotlinc", "-version").then(|| "kotlinc".to_string()))
        .or_else(|| Path::new(studio).is_file().then(|| studio.to_string()))?;
    // `JAVA_HOME` may name a runtime without the headers, such as the one of Android Studio
    let named = std::env::var("JAVA_HOME").ok();
    let system = Command::new("/usr/libexec/java_home")
        .env_remove("JAVA_HOME")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    let java_home = [named, system]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .find(|home| home.join("include/jni.h").is_file())?;
    Some((kotlinc, java_home))
}

#[test]
#[cfg(unix)]
fn the_kotlin_bindings_compile_and_run_over_jni() {
    let Some((kotlinc, java_home)) = kotlin() else {
        eprintln!("skipped: no kotlinc and JDK with JNI headers");
        return;
    };
    let notes = notes();
    let dir = scratch("kotlin");
    let jni = dir.join(format!("libshellcore_jni{}", std::env::consts::DLL_SUFFIX));
    let platform = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let mut cc = Command::new("cc");
    cc.args(["-shared", "-fPIC", "-I"]).arg(java_home.join("include"));
    cc.arg("-I").arg(java_home.join("include").join(platform)).arg("-I").arg(headers());
    cc.arg(headers().join("jni.c")).arg(&notes.library);
    run(cc.arg("-o").arg(&jni));

    let (notes_main, types_main) = harness("android/Main.kt", "Main.kt");
    for (app, name, main) in [(types(), "types", types_main), (notes, "notes_core", notes_main)] {
        let jar = dir.join(format!("{name}.jar"));
        let mut compile = Command::new(&kotlinc);
        compile.args(sources(app, "kotlin", &main)).args(["-include-runtime", "-d"]).arg(&jar);
        run(compile.env("JAVA_HOME", &java_home));
        let mut java = Command::new(java_home.join("bin/java"));
        java.arg(format!("-Dshellcore.library={}", app.library.display()));
        java.arg(format!("-Dshellcore.jni={}", jni.display()));
        java.arg("-cp").arg(&jar).arg("dev.ebe.shellcore.MainKt");
        let out = run(java.arg(serve()));
        let expected = if name == "types" { "kotlin types ok" } else { "kotlin harness ok" };
        assert!(out.contains(expected), "{out}");
    }
}

#[test]
fn the_csharp_bindings_compile_and_run() {
    let version = Command::new("dotnet").arg("--version").output();
    let recent = version.is_ok_and(|out| {
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.split('.').next().and_then(|major| major.parse::<u32>().ok()) >= Some(10)
    });
    if !recent {
        eprintln!("skipped: no .NET SDK 10 or newer");
        return;
    }
    let (notes_main, types_main) = harness("windows/Program.cs", "Program.cs");
    let project = repository().join("examples/notes_core/shells/windows/NotesShell.csproj");
    for (app, name, main) in [(types(), "types", types_main), (notes(), "notes_core", notes_main)] {
        let dir = scratch(&format!("csharp-{name}"));
        for file in sources(app, "csharp", &main) {
            std::fs::copy(&file, dir.join(file.file_name().unwrap())).unwrap();
        }
        std::fs::copy(&project, dir.join("Harness.csproj")).unwrap();
        let out = dir.join("out");
        run(Command::new("dotnet").arg("build").arg("-o").arg(&out).current_dir(&dir));
        std::fs::copy(&app.library, out.join(app.library.file_name().unwrap())).unwrap();
        let ran = run(Command::new("dotnet").arg(out.join("Harness.dll")).arg(serve()));
        let expected = if name == "types" { "csharp types ok" } else { "csharp harness ok" };
        assert!(ran.contains(expected), "{ran}");
    }
}
