//! `ebe doctor`: which of the tools a build can call are on this machine, which version each
//! is, and what is missing for which kind of project. Every check runs the tool the compiler
//! itself would run, found the same way (`$CC`, `$PKG_CONFIG`, `$EMSDK`, the `PATH`).

use std::path::Path;
use std::process::Command;

use serde_json::json;

/// How a check came out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Found and working.
    Ok,
    /// Missing, but only some projects need it.
    Optional,
    /// Missing, and every build needs it.
    Missing,
}

impl Status {
    fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Optional => "missing",
            Status::Missing => "MISSING",
        }
    }
}

struct Check {
    name: &'static str,
    status: Status,
    /// The version or path found, or what goes wrong without it.
    detail: String,
    /// What to do about it, when something is missing.
    hint: Option<&'static str>,
}

/// A tool that is asked for its version: what it is, how to run it, whether every build
/// needs it, and what to say when it is not there.
struct Tool {
    name: &'static str,
    program: String,
    args: &'static [&'static str],
    required: bool,
    /// Who needs it, said when it is missing.
    needed_for: &'static str,
    hint: &'static str,
}

/// Why a tool gave no version.
enum Failure {
    /// There is no such program.
    NotFound,
    /// It is there but failed, with the first line it wrote: a library it needs is missing.
    Broken(String),
}

fn first_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

/// The first line a program prints when asked for its version, on standard output or
/// standard error (some tools print it there).
fn version_line(program: &str, args: &[&str]) -> Result<String, Failure> {
    let out = Command::new(program).args(args).output().map_err(|_| Failure::NotFound)?;
    if !out.status.success() {
        let said = first_line(&out.stderr).or_else(|| first_line(&out.stdout)).unwrap_or_default();
        return Err(Failure::Broken(said));
    }
    first_line(&out.stdout)
        .or_else(|| first_line(&out.stderr))
        .ok_or(Failure::Broken(String::new()))
}

/// Where Xcode's copy of a tool is, as `xcrun` finds it: other toolchains (the Android NDK)
/// put tools of the same name earlier on the `PATH`. The plain name when `xcrun` cannot say.
fn xcode_tool(name: &str) -> String {
    Command::new("xcrun")
        .args(["-f", name])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| name.to_string())
}

fn tools() -> Vec<Tool> {
    let mut tools = vec![Tool {
        name: "C compiler",
        program: ebe_engine::cc(),
        args: &["--version"],
        required: true,
        needed_for: "every build: it links programs and compiles the C of vendored packages",
        hint: if cfg!(target_os = "macos") {
            "install the Xcode command line tools: xcode-select --install"
        } else if cfg!(windows) {
            "install LLVM (clang) and the Visual Studio build tools, or set CC"
        } else {
            "install a C compiler (gcc or clang), or set CC"
        },
    }];
    if cfg!(target_os = "macos") {
        // the one the C compiler drives, which need not be the first `ld` on the `PATH`
        tools.push(Tool {
            name: "linker",
            program: xcode_tool("ld"),
            args: &["-v"],
            required: true,
            needed_for: "every build",
            hint: "install the Xcode command line tools: xcode-select --install",
        });
    } else if cfg!(target_os = "linux") {
        for (program, name) in [("mold", "mold"), ("ld.lld", "lld")] {
            tools.push(Tool {
                name,
                program: program.into(),
                args: &["--version"],
                required: false,
                needed_for: "faster links; the C compiler's own linker is used without it",
                hint: "install mold or lld",
            });
        }
    }
    let pkg_config = std::env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".into());
    tools.extend([
        Tool {
            name: "pkg-config",
            program: pkg_config,
            args: &["--version"],
            required: false,
            needed_for: "packages that link libraries of the system, as raylib and SDL3 do on Linux",
            hint: "install pkg-config (or pkgconf), or set PKG_CONFIG",
        },
        Tool {
            name: "git",
            program: "git".into(),
            args: &["--version"],
            required: false,
            needed_for: "git dependencies in ebe.toml",
            hint: "install git",
        },
        Tool {
            name: "cargo",
            program: "cargo".into(),
            args: &["--version"],
            required: false,
            needed_for: "packages with [native.cargo], as wgpu and iroh",
            hint: "install Rust from https://rustup.rs",
        },
        Tool {
            name: "clang",
            program: "clang".into(),
            args: &["--version"],
            required: false,
            needed_for: "generating bindings from C headers",
            hint: "install clang",
        },
        Tool {
            name: "zig",
            program: "zig".into(),
            args: &["version"],
            required: false,
            needed_for: "building for another operating system",
            hint: "install zig from https://ziglang.org",
        },
        Tool {
            name: "emscripten",
            program: ebe_engine::emscripten_tool("EMCC", "emcc"),
            args: &["--version"],
            required: false,
            needed_for: "--target wasm32-emscripten (programs for the browser)",
            hint: "install the Emscripten SDK and set EMSDK",
        },
    ]);
    let debugger = if cfg!(target_os = "macos") { xcode_tool("lldb") } else { "gdb".into() };
    tools.push(Tool {
        name: "debugger",
        program: debugger,
        args: &["--version"],
        required: false,
        needed_for: "stepping through programs",
        hint: if cfg!(target_os = "macos") {
            "install the Xcode command line tools"
        } else {
            "install gdb"
        },
    });
    tools
}

fn check_tool(tool: &Tool) -> Check {
    let problem = match version_line(&tool.program, tool.args) {
        Ok(version) => {
            let shown = if tool.program == tool.name {
                version
            } else {
                format!("{}: {version}", tool.program)
            };
            return Check { name: tool.name, status: Status::Ok, detail: shown, hint: None };
        }
        Err(Failure::NotFound) => format!("`{}` not found", tool.program),
        Err(Failure::Broken(said)) if said.is_empty() => {
            format!("`{}` is there but does not run", tool.program)
        }
        Err(Failure::Broken(said)) => {
            format!("`{}` is there but does not run ({said})", tool.program)
        }
    };
    Check {
        name: tool.name,
        status: if tool.required { Status::Missing } else { Status::Optional },
        detail: format!("{problem}; needed for {}", tool.needed_for),
        hint: Some(tool.hint),
    }
}

/// The checks that are not of a tool: the compiler itself, its home and the daemon.
fn own_checks(root: Option<&Path>) -> Vec<Check> {
    let backends = if cfg!(feature = "llvm") { "Cranelift and LLVM" } else { "Cranelift" };
    let mut checks = vec![Check {
        name: "ebe",
        status: Status::Ok,
        detail: format!("{}, backends: {backends}", env!("EBE_VERSION")),
        hint: None,
    }];
    let home = ebe_engine::deps::ebe_home();
    checks.push(Check {
        name: "EBE_HOME",
        status: Status::Ok,
        detail: home.display().to_string(),
        hint: None,
    });
    checks.push(vendor_check());
    if let Some(root) = root {
        let daemons = ebe_daemon::client::statuses(root);
        let detail = match daemons.iter().find(|(_, own, _)| *own) {
            Some((_, _, info)) => format!("running: {info}"),
            None => "not running; the next command starts it".to_string(),
        };
        checks.push(Check { name: "daemon", status: Status::Ok, detail, hint: None });
    }
    checks
}

/// Where the packages that `vendor = true` names are, and whether they match this `ebe`.
fn vendor_check() -> Check {
    use ebe_engine::vendor;
    match vendor::root() {
        Ok(root) => {
            let count = vendor::packages(&root.dir).len();
            let mut detail =
                format!("{count} packages in {}, {}", root.dir.display(), root.origin.describe());
            // an install brings its packages and its compiler together; say when they differ
            if root.origin == vendor::Origin::Install
                && let Some(home) = root.dir.parent()
                && let Ok(text) = std::fs::read_to_string(home.join(vendor::TOOLCHAIN_FILE))
                && let Ok(toolchain) = serde_json::from_str::<serde_json::Value>(&text)
                && let Some(commit) = toolchain.get("commit").and_then(|c| c.as_str())
                && !env!("EBE_COMMIT_HASH").is_empty()
                && !commit.starts_with(env!("EBE_COMMIT_HASH"))
            {
                detail.push_str(&format!(
                    " (installed from commit {}, while this `ebe` is from {}; install again to match them)",
                    &commit[..commit.len().min(12)],
                    env!("EBE_COMMIT_HASH")
                ));
            }
            Check { name: "vendor", status: Status::Ok, detail, hint: None }
        }
        Err(error) => Check {
            name: "vendor",
            status: Status::Optional,
            detail: format!("{error}; needed for `vendor = true` dependencies"),
            hint: Some(
                "install Ebe with the install script, which brings the vendor packages along",
            ),
        },
    }
}

/// What building for the phone target that `--target` named takes, and what running on
/// one does: the kit of the system (Xcode's iOS SDK, the Android NDK), the LLVM backend,
/// and a simulator or a device. Nothing for this machine's own target.
fn target_checks() -> Vec<Check> {
    let target = ebe_sema::target::current();
    if !target.is_mobile() {
        return Vec::new();
    }
    let mut checks = Vec::new();
    // what is missing here is missing for every build the user asked about
    let found =
        |name: &'static str, detail: String| Check { name, status: Status::Ok, detail, hint: None };
    let missing = |name: &'static str, detail: String, hint: Option<&'static str>| Check {
        name,
        status: Status::Missing,
        detail,
        hint,
    };
    let optional = |name: &'static str, detail: String, hint: Option<&'static str>| Check {
        name,
        status: Status::Optional,
        detail,
        hint,
    };
    checks.push(if cfg!(feature = "llvm") {
        found("backend", format!("LLVM, which builds for {}", target.triple()))
    } else {
        missing(
            "backend",
            format!(
                "this `ebe` was built without the LLVM backend, which builds for {}",
                target.triple()
            ),
            Some("build `ebe` with `--features llvm`"),
        )
    });
    let kit_name = if target.is_ios() { "ios sdk" } else { "android ndk" };
    checks.push(match ebe_engine::toolchain::kit_of(target) {
        Ok(Some(kit)) => found(kit_name, format!("{}, {}", kit.version, kit.sysroot.display())),
        Ok(None) => found(kit_name, "not needed".to_string()),
        // the error says what to install
        Err(error) => missing(kit_name, error, None),
    });
    // a package with `[native.cargo]` is built by cargo for the phone
    match ebe_engine::rust_target(target) {
        Some((triple, Some(true))) => checks.push(found("rust target", triple.to_string())),
        Some((triple, Some(false))) => checks.push(optional(
            "rust target",
            format!("the Rust toolchain has no standard library for {triple}; packages with [native.cargo] need it, as wgpu does"),
            Some(if target.is_ios() {
                "run `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`"
            } else {
                "run `rustup target add aarch64-linux-android`"
            }),
        )),
        // no cargo, which the checks above say, or a `rustc` that did not answer
        Some((_, None)) | None => {}
    }
    if target.is_ios() {
        if target.is_simulator() {
            checks.push(match crate::device::simulators() {
                Ok(listed) => found("simulator", listed),
                Err(error) => optional(
                    "simulator",
                    format!("{error}; needed for `ebe run` and `ebe test`"),
                    None,
                ),
            });
        } else {
            // what an iPhone asks of an app before it starts it
            checks.push(match ebe_engine::signing::summary() {
                Ok(listed) => found("ios signing", listed),
                Err(error) => optional(
                    "ios signing",
                    format!("{error}; needed to put an app on an iPhone"),
                    None,
                ),
            });
            checks.push(match crate::device::iphones_known() {
                Ok(listed) => found("iphone", listed),
                Err(error) => optional("iphone", format!("{error}; needed for `ebe run`"), None),
            });
        }
    } else {
        // what makes an app's package of a program; a program for the shell needs none of it
        use ebe_engine::toolchain;
        checks.push(match toolchain::android_build_tools() {
            Some(dir) => found("android build tools", dir.display().to_string()),
            None => optional(
                "android build tools",
                "not found; `aapt2`, `d8`, `zipalign` and `apksigner` make an app's package (`ebe bundle`, `ebe run`)".to_string(),
                Some("install \"Android SDK Build-Tools\" with Android Studio's SDK manager"),
            ),
        });
        checks.push(
            match toolchain::android_platform_jar(ebe_engine::bundle::android_target_sdk()) {
                Some(jar) => found("android platform", jar.display().to_string()),
                None => optional(
                    "android platform",
                    "not found; an app's Java code and manifest are compiled against one"
                        .to_string(),
                    Some("install \"Android SDK Platform\" with Android Studio's SDK manager"),
                ),
            },
        );
        checks.push(match toolchain::java_home() {
            Some(home) => found("java", home.display().to_string()),
            None => optional(
                "java",
                "no Java development kit found; an app's Java code is compiled with one"
                    .to_string(),
                Some("set JAVA_HOME, or install Android Studio, which has one"),
            ),
        });
        checks.push(match crate::device::android_devices() {
            Ok(listed) => found("android device", listed),
            Err(error) => optional(
                "android device",
                format!("{error}; needed for `ebe run` and `ebe test`"),
                None,
            ),
        });
    }
    checks
}

/// Run the checks and print them; fails when something every build needs is missing.
pub fn run(json_out: bool, root: Option<&Path>) -> Result<bool, String> {
    let tools = tools();
    // each check starts a process; together they take as long as the slowest
    let tool_checks: Vec<Check> = std::thread::scope(|s| {
        let handles: Vec<_> = tools.iter().map(|t| s.spawn(move || check_tool(t))).collect();
        handles.into_iter().map(|h| h.join().expect("a check panicked")).collect()
    });
    let mut checks = own_checks(root);
    checks.extend(tool_checks);
    checks.extend(target_checks());
    let healthy = checks.iter().all(|c| c.status != Status::Missing);
    if json_out {
        let list: Vec<_> = checks
            .iter()
            .map(|c| {
                json!({
                    "name": c.name,
                    "status": match c.status { Status::Ok => "ok", Status::Optional => "optional", Status::Missing => "missing" },
                    "detail": c.detail,
                    "hint": c.hint,
                })
            })
            .collect();
        println!("{}", json!({ "healthy": healthy, "checks": list }));
        return Ok(healthy);
    }
    let width = checks.iter().map(|c| c.name.len()).max().unwrap_or(0);
    for c in &checks {
        println!("{:<7}  {:<width$}  {}", c.status.word(), c.name, c.detail);
        if let Some(hint) = c.hint {
            println!("{:<7}  {:<width$}  -> {hint}", "", "");
        }
    }
    if !healthy {
        let builds = match ebe_sema::target::current() {
            target if target.is_host() => "every build needs".to_string(),
            target => format!("a build for {} needs", target.triple()),
        };
        println!("\nSomething {builds} is missing; see above.");
    }
    Ok(healthy)
}
