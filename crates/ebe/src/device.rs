//! Running what was built for a phone: in the iOS simulator of this Mac, on an iPhone
//! through `devicectl`, or on an Android phone or emulator through `adb`.
//!
//! `ebe run --device <name>` says which device, whatever its kind; without it each kind
//! has a variable of the environment, named below, and a sensible choice of its own.
//!
//! A plain program (one that is not an app) runs in a simulator much as it runs here: the
//! simulator shares this machine's files, so `simctl spawn` starts the built file where it
//! is. A simulator that is running is used; when none is, the newest iPhone is started and
//! waited for. `EBE_IOS_SIMULATOR` names another, by its name or its identifier.
//!
//! An Android device has files of its own: the program is copied to a directory under
//! `/data/local/tmp`, the one place the shell user may start programs from, and runs in
//! `adb shell`. A device that is connected is used (`EBE_ANDROID_DEVICE` or `ANDROID_SERIAL`
//! says which of several); when none is, the first virtual device is started
//! (`EBE_ANDROID_AVD` names another) and waited for.
//!
//! An iPhone runs apps only, and only those signed for it (`ebe_bundle::signing`). The
//! phones Xcode knows are asked of `devicectl`, which also installs the app and starts it
//! with its output here. A phone that is paired and in reach is used (`EBE_IOS_DEVICE` says
//! which of several, by name or identifier).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use ebe_engine::runner::Launcher;
use ebe_sema::target::Target;

const XCRUN: &str = "/usr/bin/xcrun";

/// The device `--device` named.
static ASKED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Use the device of this name or identifier, as `ebe run --device` asks.
pub fn ask_for(device: &str) {
    let _ = ASKED.set(device.to_string());
}

/// The device asked for: with `--device`, or else in the first of `variables` that is set.
fn asked(variables: &[&str]) -> Option<(String, String)> {
    if let Some(device) = ASKED.get() {
        return Some((device.clone(), "--device".to_string()));
    }
    variables.iter().find_map(|name| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.is_empty())
            .map(|value| (value, name.to_string()))
    })
}

/// How programs built for the current target start, or `None` when they are this machine's
/// own and start as any program does. An error says what it would take.
pub fn launcher() -> Result<Option<Launcher>, String> {
    let target = ebe_sema::target::current();
    if target.is_host() {
        return Ok(None);
    }
    if target.is_ios() && target.is_simulator() {
        let device = simulator()?;
        // what a program of the simulator is started with, and a shell on the way loses
        let dyld = [
            "DYLD_ROOT_PATH",
            "DYLD_SHARED_CACHE_DIR",
            "DYLD_FALLBACK_FRAMEWORK_PATH",
            "DYLD_FALLBACK_LIBRARY_PATH",
        ]
        .into_iter()
        .filter_map(|name| {
            let value = simctl(&["getenv", &device, name]).ok()?.trim_end_matches('\n').to_string();
            (!value.is_empty()).then(|| (name.to_string(), value))
        })
        .collect();
        return Ok(Some(Launcher::Simulator { device, dyld }));
    }
    if target.is_android() {
        let adb = adb()?;
        let serial = android_device(&adb)?;
        // one directory a project, so that two do not run over each other's files
        let root = std::env::current_dir().unwrap_or_default();
        let name: String = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let remote = format!("/data/local/tmp/ebe/{name}-{:08x}", path_number(&root));
        return Ok(Some(Launcher::Adb { adb, serial, remote }));
    }
    Err(match target {
        _ if target.is_wasm() => "a build for the browser runs in a page: `ebe run --target wasm32-emscripten`".to_string(),
        _ if target.is_ios() => {
            "a plain program does not run on an iPhone, which starts apps only; run it in the simulator with `--target ios-sim`"
                .to_string()
        }
        _ => format!("`ebe` does not run programs built for {}", Target::triple(target)),
    })
}

/// Install the app at `app` where apps built for the current target run, start it with
/// `args` and stay with it until it ends: what it writes comes here, and a Ctrl-C goes to it.
/// `id` is the app's identifier, and `activity` the class Android starts it with.
pub fn run_app(
    app: &Path,
    id: &str,
    activity: Option<&str>,
    args: &[String],
) -> Result<std::process::ExitCode, String> {
    let target = ebe_sema::target::current();
    if target.is_android() {
        return run_android_app(app, id, activity.ok_or("the app has no activity to start")?, args);
    }
    if !target.is_ios() {
        return Err(format!(
            "`ebe run` does not start apps on {}; `ebe bundle --target ..` made {}",
            target.triple(),
            app.display()
        ));
    }
    if !target.is_simulator() {
        return run_iphone_app(app, id, args);
    }
    let device = simulator()?;
    simctl(&["install", &device, &app.to_string_lossy()])?;
    // `simctl` waits for the app, hands it the signals it gets, and says nothing of how it ended
    let status = Command::new(XCRUN)
        .args(["simctl", "launch", "--console-pty", "--terminate-running-process", &device, id])
        .args(args)
        .status()
        .map_err(|error| format!("cannot run xcrun simctl: {error}"))?;
    Ok(std::process::ExitCode::from(status.code().unwrap_or(1) as u8))
}

/// An iPhone or iPad that Xcode knows, as `devicectl` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Iphone {
    /// The name its owner gave it.
    pub name: String,
    /// What `devicectl` knows it by.
    pub id: String,
    /// The hardware's identifier, which provisioning profiles list.
    pub udid: String,
    /// What it is and what it runs: `iPhone 17 Pro, iOS 27.2`.
    pub what: String,
    /// Whether it can be talked to now: paired, and near or plugged in.
    pub in_reach: bool,
    /// Whether it runs apps that come from a developer and not from the store.
    pub developer_mode: bool,
}

/// The phones and tablets in what `devicectl list devices --json-output` wrote.
fn iphones_in(listing: &str) -> Result<Vec<Iphone>, String> {
    let listing: serde_json::Value = serde_json::from_str(listing)
        .map_err(|e| format!("what `devicectl` wrote is not JSON: {e}"))?;
    let text = |value: &serde_json::Value, path: &[&str]| {
        path.iter()
            .try_fold(value, |at, key| at.get(key))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let devices = listing
        .get("result")
        .and_then(|r| r.get("devices"))
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(devices
        .iter()
        .filter(|device| {
            text(device, &["hardwareProperties", "platform"]) == "iOS"
                && text(device, &["hardwareProperties", "reality"]) == "physical"
        })
        .map(|device| {
            let model = text(device, &["hardwareProperties", "marketingName"]);
            Iphone {
                name: text(device, &["deviceProperties", "name"]),
                id: text(device, &["identifier"]),
                udid: text(device, &["hardwareProperties", "udid"]),
                what: format!(
                    "{}, iOS {}",
                    if model.is_empty() {
                        text(device, &["hardwareProperties", "deviceType"])
                    } else {
                        model
                    },
                    text(device, &["deviceProperties", "osVersionNumber"])
                ),
                in_reach: text(device, &["connectionProperties", "pairingState"]) == "paired"
                    && !matches!(
                        text(device, &["connectionProperties", "tunnelState"]).as_str(),
                        "unavailable" | ""
                    ),
                developer_mode: text(device, &["deviceProperties", "developerModeStatus"])
                    == "enabled",
            }
        })
        .collect())
}

/// A file of this process under the system's temporary directory.
fn scratch_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ebe-{}-{name}", std::process::id()))
}

/// The phones and tablets Xcode knows.
fn iphones() -> Result<Vec<Iphone>, String> {
    // a file is the one form of its answers `devicectl` keeps the same between versions
    let file = scratch_file("devices.json");
    let out = Command::new(XCRUN)
        .args(["devicectl", "list", "devices", "--quiet", "--timeout", "30", "--json-output"])
        .arg(&file)
        .output()
        .map_err(|e| format!("could not run `xcrun devicectl`: {e}; it comes with Xcode"))?;
    let listing = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    if !out.status.success() {
        return Err(format!(
            "`xcrun devicectl list devices` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    iphones_in(
        &listing.map_err(|e| format!("`xcrun devicectl list devices` wrote no answer: {e}"))?,
    )
}

/// The phone to use among `all`: the one `asked` for (and who asked), or the only one in
/// reach.
fn choose_iphone(all: &[Iphone], asked: Option<(String, String)>) -> Result<Iphone, String> {
    let known = || {
        let names: Vec<String> = all
            .iter()
            .map(|p| {
                format!("{} ({})", p.name, if p.in_reach { "in reach" } else { "out of reach" })
            })
            .collect();
        if names.is_empty() {
            "Xcode knows no iPhone".to_string()
        } else {
            format!("Xcode knows {}", names.join(", "))
        }
    };
    let chosen = match asked {
        Some((asked, by)) => all
            .iter()
            .find(|p| {
                p.name == asked
                    || p.id.eq_ignore_ascii_case(&asked)
                    || p.udid.eq_ignore_ascii_case(&asked)
            })
            .ok_or_else(|| format!("{by} names `{asked}`; {}", known()))?,
        None => {
            let near: Vec<&Iphone> = all.iter().filter(|p| p.in_reach).collect();
            match near.as_slice() {
                [one] => *one,
                [] => {
                    return Err(format!(
                        "no iPhone is in reach ({}): plug one in or bring it to this Mac's network, unlocked; a phone \
                         is paired the first time Xcode's Devices window shows it",
                        known()
                    ));
                }
                several => {
                    let names: Vec<&str> = several.iter().map(|p| p.name.as_str()).collect();
                    return Err(format!(
                        "several iPhones are in reach ({}): name one with `--device`, or in `EBE_IOS_DEVICE`",
                        names.join(", ")
                    ));
                }
            }
        }
    };
    if !chosen.in_reach {
        return Err(format!(
            "the iPhone `{}` is out of reach: plug it in or bring it to this Mac's network, unlocked",
            chosen.name
        ));
    }
    if !chosen.developer_mode {
        return Err(format!(
            "the iPhone `{}` has Developer Mode off, and runs apps of the store only: turn it on under Settings, \
             Privacy & Security, Developer Mode",
            chosen.name
        ));
    }
    Ok(chosen.clone())
}

/// The iPhone apps are installed on and started: the one asked for, or the only one in reach.
pub fn iphone() -> Result<Iphone, String> {
    choose_iphone(&iphones()?, asked(&["EBE_IOS_DEVICE"]))
}

/// The iPhones Xcode knows in a few words, for `ebe doctor`.
pub fn iphones_known() -> Result<String, String> {
    let all = iphones()?;
    let near: Vec<String> =
        all.iter().filter(|p| p.in_reach).map(|p| format!("{} ({})", p.name, p.what)).collect();
    if near.is_empty() {
        return Err(if all.is_empty() {
            "Xcode knows no iPhone: plug one in and accept the question on its screen".to_string()
        } else {
            format!("none of the {} iPhones Xcode knows is in reach", all.len())
        });
    }
    Ok(format!("{} in reach ({} known)", near.join(", "), all.len()))
}

/// Install the app on the iPhone and start it, with what it writes here until it ends.
fn run_iphone_app(app: &Path, id: &str, args: &[String]) -> Result<std::process::ExitCode, String> {
    let phone = iphone()?;
    eprintln!("Installing on {}", phone.name);
    let installed = Command::new(XCRUN)
        .args(["devicectl", "device", "install", "app", "--quiet", "--device", &phone.id])
        .arg(app)
        .output()
        .map_err(|e| format!("could not run `xcrun devicectl`: {e}"))?;
    if !installed.status.success() {
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&installed.stdout),
            String::from_utf8_lossy(&installed.stderr)
        );
        return Err(format!(
            "the iPhone `{}` did not take {}: {}",
            phone.name,
            app.display(),
            said.trim()
        ));
    }
    // `devicectl` waits for the app, hands it the signals it gets, and connects its output;
    // `--` so that the program's own options are not read as `devicectl`'s
    let status = Command::new(XCRUN)
        .args([
            "devicectl",
            "device",
            "process",
            "launch",
            "--quiet",
            "--console",
            "--terminate-existing",
            "--device",
            &phone.id,
            "--",
            id,
        ])
        .args(args)
        .status()
        .map_err(|e| format!("could not run `xcrun devicectl`: {e}"))?;
    Ok(std::process::ExitCode::from(status.code().unwrap_or(1) as u8))
}

/// A word of a command for the device's shell, quoted so that the shell leaves it as it is.
fn shell_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// The process of the app `id` on the device, when it runs.
fn android_pid(adb: &Path, serial: &str, id: &str) -> Option<String> {
    let out = adb_output(adb, &["-s", serial, "shell", "pidof", id]).ok()?;
    out.split_whitespace().next().map(str::to_string)
}

/// Install the package at `apk` on the Android device, start its activity and show what
/// the program prints (the log's lines tagged `ebe`, and what Android says of a crash)
/// until its process is gone. Ctrl-C stops the app.
fn run_android_app(
    apk: &Path,
    id: &str,
    activity: &str,
    args: &[String],
) -> Result<std::process::ExitCode, String> {
    let adb = adb()?;
    let serial = android_device(&adb)?;
    adb_output(&adb, &["-s", &serial, "install", "-r", &apk.to_string_lossy()])?;
    // an earlier run goes first: the activity would be handed to it otherwise
    let _ = adb_output(&adb, &["-s", &serial, "shell", "am", "force-stop", id]);
    // the log from here on: the device's clock, in the form `logcat -T` reads
    let since = adb_output(&adb, &["-s", &serial, "shell", "date", "+'%m-%d %H:%M:%S.000'"])?
        .trim()
        .to_string();
    let mut start = format!("am start -W -n {}", shell_word(&format!("{id}/{activity}")));
    // each argument a string of its own, which the activity puts together again
    for (at, arg) in args.iter().enumerate() {
        start.push_str(&format!(" --es arg{at} {}", shell_word(arg)));
    }
    let started = adb_output(&adb, &["-s", &serial, "shell", &start])?;
    if started.contains("Error") {
        return Err(format!("the app did not start: {}", started.trim()));
    }
    let mut pid = None;
    for _ in 0..50 {
        pid = android_pid(&adb, &serial, id);
        if pid.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // a program that is over already has left its lines in the log all the same
    let mut log = Command::new(&adb);
    log.args(["-s", &serial, "logcat", "-v", "raw", "-T", &since]);
    if let Some(pid) = &pid {
        log.arg(format!("--pid={pid}"));
    }
    log.args(["ebe:V", "AndroidRuntime:E", "libc:F", "*:S"]);
    // Ctrl-C ends the app, not only this command
    crate::watch::interrupt::install();
    let mut log = log
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run adb logcat: {error}"))?;
    let lines = log.stdout.take().map(|out| {
        std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                // an emulator's OpenGL writes these on the program's standard error
                if line.starts_with("s_glBindAttribLocation: ")
                    || line.starts_with("--------- beginning of ")
                {
                    continue;
                }
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "{line}");
                let _ = out.flush();
            }
        })
    });
    loop {
        std::thread::sleep(Duration::from_millis(300));
        if crate::watch::interrupt::requested() {
            let _ = adb_output(&adb, &["-s", &serial, "shell", "am", "force-stop", id]);
            break;
        }
        if pid.is_none() || android_pid(&adb, &serial, id) != pid {
            // the last lines are on their way
            std::thread::sleep(Duration::from_millis(400));
            break;
        }
    }
    let _ = log.kill();
    let _ = log.wait();
    if let Some(lines) = lines {
        let _ = lines.join();
    }
    Ok(std::process::ExitCode::SUCCESS)
}

fn simctl(args: &[&str]) -> Result<String, String> {
    let out = Command::new(XCRUN).arg("simctl").args(args).output().map_err(|e| {
        format!("could not run `xcrun simctl`: {e}; the iOS simulator comes with Xcode")
    })?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!("`xcrun simctl {}` failed: {}", args.join(" "), said.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A device of `simctl list devices`: its name, its identifier and whether it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Device {
    name: String,
    id: String,
    booted: bool,
}

/// The devices in what `simctl list devices available` printed, in its order: older
/// systems first, and within a system the order of Xcode's own list.
fn devices(listing: &str) -> Vec<Device> {
    listing
        .lines()
        .filter(|line| line.starts_with("    "))
        .filter_map(|line| {
            // `    iPhone 17 Pro (4DA9905A-18CC-46AD-BF00-E16B61853E02) (Booted) `
            let line = line.trim();
            let (rest, state) = line.rsplit_once(" (")?;
            let (name, id) = rest.rsplit_once(" (")?;
            let id = id.strip_suffix(')')?;
            let looks_like_an_id =
                id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
            looks_like_an_id.then(|| Device {
                name: name.to_string(),
                id: id.to_string(),
                booted: state.trim_end().trim_end_matches(')') == "Booted",
            })
        })
        .collect()
}

/// The simulators of this Mac in a few words, for `ebe doctor`: how many, and the one
/// `ebe run` would use.
pub fn simulators() -> Result<String, String> {
    let all = devices(&simctl(&["list", "devices", "available"])?);
    let chosen = all
        .iter()
        .find(|d| d.booted)
        .or_else(|| all.iter().rev().find(|d| d.name.starts_with("iPhone")))
        .ok_or("there is no iOS simulator: add one in Xcode (Settings, Components)")?;
    Ok(format!(
        "{}{} ({} in all)",
        chosen.name,
        if chosen.booted { ", running" } else { "" },
        all.len()
    ))
}

/// The Android devices `ebe run` can use in a few words, for `ebe doctor`: the ones
/// connected, or the virtual ones that can be started.
pub fn android_devices() -> Result<String, String> {
    let adb = adb()?;
    let ready: Vec<String> = adb_devices(&adb_output(&adb, &["devices"])?)
        .into_iter()
        .filter(|(_, state)| state == "device")
        .map(|(serial, _)| serial)
        .collect();
    if !ready.is_empty() {
        return Ok(format!("{} connected", ready.join(", ")));
    }
    let avds = virtual_devices().unwrap_or_default();
    if avds.is_empty() {
        return Err(
            "no Android device is connected and there is no virtual one: connect a phone with USB \
                    debugging on, or make a virtual device in Android Studio (Device Manager)"
                .to_string(),
        );
    }
    Ok(format!(
        "none connected; `ebe run` starts the virtual device {} ({} in all)",
        avds[0],
        avds.len()
    ))
}

/// The emulator of the Android SDK, and the names of its virtual devices.
fn emulator() -> Option<PathBuf> {
    ebe_engine::toolchain::android_sdk()
        .map(|sdk| {
            sdk.join("emulator").join(if cfg!(windows) { "emulator.exe" } else { "emulator" })
        })
        .filter(|emulator| emulator.is_file())
}

fn virtual_devices() -> Option<Vec<String>> {
    let listing = Command::new(emulator()?).arg("-list-avds").output().ok()?;
    let listing = String::from_utf8_lossy(&listing.stdout).into_owned();
    // the emulator may print notes among the names
    Some(
        listing
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.contains(' ') && !l.contains(':'))
            .map(str::to_string)
            .collect(),
    )
}

/// The simulator to use, running: its identifier.
fn simulator() -> Result<String, String> {
    let all = devices(&simctl(&["list", "devices", "available"])?);
    let chosen = match asked(&["EBE_IOS_SIMULATOR"]) {
        Some((asked, by)) => all
            .iter()
            .rev()
            .find(|d| d.id == asked || d.name == asked)
            .ok_or_else(|| format!("{by} names `{asked}`, which `xcrun simctl list devices available` does not list"))?,
        None => all
            .iter()
            .find(|d| d.booted)
            .or_else(|| all.iter().rev().find(|d| d.name.starts_with("iPhone")))
            .ok_or("there is no iOS simulator: add one in Xcode (Settings, Components), or with `xcrun simctl create`")?,
    };
    if !chosen.booted {
        eprintln!("Starting the simulator {}", chosen.name);
        // starts it when it is off, and returns once it can run programs
        simctl(&["bootstatus", &chosen.id, "-b"])?;
    }
    Ok(chosen.id.clone())
}

/// A number that tells one path from another (FNV-1a), the same in every run.
fn path_number(path: &Path) -> u32 {
    path.to_string_lossy()
        .bytes()
        .fold(0x811c_9dc5u32, |hash, byte| (hash ^ byte as u32).wrapping_mul(0x0100_0193))
}

/// `adb` of the Android SDK, or the one on `PATH`.
fn adb() -> Result<PathBuf, String> {
    let name = if cfg!(windows) { "adb.exe" } else { "adb" };
    if let Some(sdk) = ebe_engine::toolchain::android_sdk() {
        let adb = sdk.join("platform-tools").join(name);
        if adb.is_file() {
            return Ok(adb);
        }
    }
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|dir| dir.join(name)).find(|adb| adb.is_file())
    });
    on_path.ok_or_else(|| {
        "`adb` was not found: running on Android takes the platform tools of the Android SDK; install them with \
         Android Studio (SDK Manager, SDK Tools) or `sdkmanager --install platform-tools`, or set `ANDROID_HOME`"
            .to_string()
    })
}

fn adb_output(adb: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(adb)
        .args(args)
        .output()
        .map_err(|e| format!("could not run {}: {e}", adb.display()))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!("`adb {}` failed: {}", args.join(" "), said.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The devices in what `adb devices` printed, each with its state: `device` for one that
/// is ready, `offline`, `unauthorized`.
fn adb_devices(listing: &str) -> Vec<(String, String)> {
    listing
        .lines()
        .skip_while(|line| !line.starts_with("List of devices"))
        .skip(1)
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.to_string(), words.next()?.to_string()))
        })
        .collect()
}

/// The Android device to use, ready to run programs: its serial.
fn android_device(adb: &Path) -> Result<String, String> {
    let asked = asked(&["EBE_ANDROID_DEVICE", "ANDROID_SERIAL"]).map(|(device, _)| device);
    let listed = adb_devices(&adb_output(adb, &["devices"])?);
    let serial = match asked {
        Some(asked) => match listed.iter().find(|(serial, _)| *serial == asked) {
            Some((serial, state)) if state == "device" => serial.clone(),
            Some((_, state)) => {
                return Err(format!(
                    "the Android device `{asked}` is {state}; `adb devices` says what is connected"
                ));
            }
            None => {
                return Err(format!(
                    "the Android device `{asked}` is not connected; `adb devices` says what is"
                ));
            }
        },
        None => {
            let ready: Vec<&String> = listed
                .iter()
                .filter(|(_, state)| state == "device")
                .map(|(serial, _)| serial)
                .collect();
            match ready.as_slice() {
                [one] => (*one).clone(),
                [] => match listed.first() {
                    // a virtual device that is starting
                    Some((serial, _)) if serial.starts_with("emulator-") => {
                        wait_for_emulator(adb, "the Android virtual device")?
                    }
                    // a phone that has not allowed this computer yet
                    Some((serial, state)) if state == "unauthorized" => {
                        return Err(format!(
                            "the Android device `{serial}` has not allowed this computer: accept the question on its screen"
                        ));
                    }
                    _ => start_emulator(adb)?,
                },
                several => {
                    let names: Vec<&str> = several.iter().map(|s| s.as_str()).collect();
                    return Err(format!(
                        "several Android devices are connected ({}): name one with `--device`, or in `EBE_ANDROID_DEVICE`",
                        names.join(", ")
                    ));
                }
            }
        }
    };
    let abis = adb_output(adb, &["-s", &serial, "shell", "getprop", "ro.product.cpu.abilist"])?;
    if !abis.split(',').any(|abi| abi.trim() == "arm64-v8a") {
        return Err(format!(
            "the Android device `{serial}` runs programs for {}, and `ebe` builds for arm64-v8a only",
            abis.trim()
        ));
    }
    Ok(serial)
}

/// Start a virtual device and wait until it runs programs: its serial.
fn start_emulator(adb: &Path) -> Result<String, String> {
    let no_device = "no Android device is connected, and there is no virtual one to start: connect a phone with USB \
                     debugging on, or make a virtual device in Android Studio (Device Manager)";
    let emulator = emulator().ok_or(no_device)?;
    let avds = virtual_devices().unwrap_or_default();
    let avd = match std::env::var("EBE_ANDROID_AVD").ok().filter(|name| !name.is_empty()) {
        Some(asked) => avds
            .iter()
            .find(|avd| **avd == asked)
            .ok_or_else(|| {
                format!(
                    "EBE_ANDROID_AVD names `{asked}`, which `emulator -list-avds` does not list"
                )
            })?
            .clone(),
        None => avds.first().ok_or(no_device)?.clone(),
    };
    eprintln!("Starting the Android virtual device {avd}");
    // it goes on running after `ebe` ends, as a simulator does
    Command::new(&emulator)
        .args(["-avd", &avd, "-no-snapshot-save", "-no-boot-anim"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", emulator.display()))?;
    wait_for_emulator(adb, &format!("the Android virtual device {avd}"))
}

/// Wait until the virtual device that is starting runs programs: its serial. `what` names
/// it in the error.
fn wait_for_emulator(adb: &Path, what: &str) -> Result<String, String> {
    let patience = Instant::now() + Duration::from_secs(240);
    let mut asked_again = Instant::now();
    loop {
        let emulator = adb_devices(&adb_output(adb, &["devices"]).unwrap_or_default())
            .into_iter()
            .find(|(serial, _)| serial.starts_with("emulator-"));
        match emulator {
            Some((serial, state)) if state == "device" => {
                // the system is up some time after `adb` can talk to it
                let booted =
                    adb_output(adb, &["-s", &serial, "shell", "getprop", "sys.boot_completed"])
                        .unwrap_or_default();
                if booted.trim() == "1" {
                    return Ok(serial);
                }
            }
            // `adb` reached the device before it knew this computer's key, and goes on
            // believing it was turned away until it connects anew
            Some((serial, state))
                if state == "unauthorized" && asked_again.elapsed() >= Duration::from_secs(5) =>
            {
                let _ = adb_output(adb, &["-s", &serial, "reconnect"]);
                asked_again = Instant::now();
            }
            _ => {}
        }
        if Instant::now() >= patience {
            return Err(format!("{what} did not start in four minutes"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_gives_its_devices() {
        let listing = "== Devices ==\n-- iOS 17.5 --\n    iPhone 15 (4DB54403-9A7A-4957-8153-352A9E7EA085) (Shutdown) \n\
                       -- iOS 26.5 --\n    iPhone 17 Pro (4DA9905A-18CC-46AD-BF00-E16B61853E02) (Booted) \n\
                       \x20   iPad Pro 13-inch (M4) (8CBA237A-4313-4504-86AB-4A3AB2F6A362) (Shutdown) \n\
                       -- Unavailable: com.apple.CoreSimulator.SimRuntime.iOS-18-2 --\n";
        let found = devices(listing);
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].name.as_str(), found[0].booted), ("iPhone 15", false));
        assert_eq!((found[1].name.as_str(), found[1].booted), ("iPhone 17 Pro", true));
        assert_eq!(found[1].id, "4DA9905A-18CC-46AD-BF00-E16B61853E02");
        assert_eq!(found[2].name, "iPad Pro 13-inch (M4)");
    }

    #[test]
    fn devicectl_lists_the_phones_xcode_knows() {
        let listing = r#"{"info":{"outcome":"success"},"result":{"devices":[
            {"identifier":"FFDD3D9C-0000-0000-0000-D4FA180F9F5A",
             "connectionProperties":{"pairingState":"paired","tunnelState":"disconnected","transportType":"localNetwork"},
             "deviceProperties":{"name":"Mine","osVersionNumber":"27.2","developerModeStatus":"enabled"},
             "hardwareProperties":{"platform":"iOS","reality":"physical","deviceType":"iPhone","marketingName":"iPhone 17 Pro","udid":"00008150-000A11112222401C"}},
            {"identifier":"113FA6B5-0000-0000-0000-1496AB708D66",
             "connectionProperties":{"pairingState":"paired","tunnelState":"unavailable"},
             "deviceProperties":{"name":"Old","osVersionNumber":"26.5","developerModeStatus":"disabled"},
             "hardwareProperties":{"platform":"iOS","reality":"physical","deviceType":"iPhone","udid":"00008120-000A11112222401C"}},
            {"identifier":"0A0A0A0A-0000-0000-0000-1496AB708D66",
             "connectionProperties":{"pairingState":"paired","tunnelState":"connected"},
             "deviceProperties":{"name":"Watch","osVersionNumber":"26.5","developerModeStatus":"enabled"},
             "hardwareProperties":{"platform":"watchOS","reality":"physical","deviceType":"appleWatch","udid":"00008310-000A11112222401C"}}
        ]}}"#;
        let phones = iphones_in(listing).unwrap();
        assert_eq!(phones.len(), 2);
        assert_eq!(phones[0].what, "iPhone 17 Pro, iOS 27.2");
        assert_eq!((phones[0].in_reach, phones[0].developer_mode), (true, true));
        assert_eq!(phones[1].what, "iPhone, iOS 26.5");
        assert_eq!((phones[1].in_reach, phones[1].developer_mode), (false, false));

        // the only one in reach, or the one named: by name or by either identifier
        assert_eq!(choose_iphone(&phones, None).unwrap().name, "Mine");
        let by =
            |name: &str| choose_iphone(&phones, Some((name.to_string(), "--device".to_string())));
        assert_eq!(by("Mine").unwrap().udid, "00008150-000A11112222401C");
        assert_eq!(by("00008150-000a11112222401c").unwrap().name, "Mine");
        assert_eq!(by("ffdd3d9c-0000-0000-0000-d4fa180f9f5a").unwrap().name, "Mine");
        assert!(by("Old").unwrap_err().contains("out of reach"));
        let unknown = by("Other").unwrap_err();
        assert!(
            unknown.contains("--device names `Other`")
                && unknown.contains("Mine (in reach), Old (out of reach)"),
            "{unknown}"
        );
        assert!(choose_iphone(&phones[1..], None).unwrap_err().contains("no iPhone is in reach"));
        let mut two = phones.clone();
        two[1].in_reach = true;
        assert!(
            choose_iphone(&two, None)
                .unwrap_err()
                .contains("several iPhones are in reach (Mine, Old)")
        );
        two[0].developer_mode = false;
        assert!(by("Mine").is_ok());
        assert!(choose_iphone(&two[..1], None).unwrap_err().contains("Developer Mode off"));
    }

    #[test]
    fn adb_lists_devices_with_their_state() {
        let listing = "* daemon started successfully\nList of devices attached\nemulator-5554\tdevice\n2B051FDH2000XY\tunauthorized\n\n";
        assert_eq!(
            adb_devices(listing),
            [
                ("emulator-5554".to_string(), "device".to_string()),
                ("2B051FDH2000XY".to_string(), "unauthorized".to_string())
            ]
        );
        assert!(adb_devices("List of devices attached\n\n").is_empty());
    }
}
