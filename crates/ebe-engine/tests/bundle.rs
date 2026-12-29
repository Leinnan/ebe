//! `ebe bundle`: the layout each system installs programs in, from `[metadata]`.

mod common;

use common::{Workspace, render};
use ebe_engine::metadata::MetadataTarget;

fn png(side: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(side, side, image::Rgba([10, 20, 30, 255]));
    let mut out = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

const MANIFEST: &str = "[package]\nname = \"game\"\nversion = \"1.2.0\"\n\n\
    [metadata]\nname = \"The Game\"\nid = \"dev.example.game\"\nicon = \"icon.png\"\n\
    description = \"Push rocks\"\ncategories = [\"Game\"]\nresources = [\"assets\"]\n\
    windows_subsystem = \"gui\"\n\n\
    [bin.tool]\npackage = \"tool\"\n\n[bin.tool.metadata]\nname = \"The Tool\"\nid = \"dev.example.tool\"\n\
    windows_subsystem = \"console\"\n";

fn project() -> (Workspace, Vec<(String, std::path::PathBuf)>) {
    let ws = Workspace::with_manifest(
        MANIFEST,
        &[
            ("src/main.ebe", "fn main() {}\n"),
            ("src/tool/tool.ebe", "fn main() {}\n"),
            ("assets/levels/one.txt", "level one\n"),
        ],
    );
    std::fs::write(ws.path("icon.png"), png(1024)).unwrap();
    let result = ws.engine().build();
    assert!(result.error.is_none(), "{}", render(&ws.root, &result));
    let outputs = result.outputs.clone();
    (ws, outputs)
}

fn bundle(
    ws: &Workspace,
    outputs: &[(String, std::path::PathBuf)],
    target: MetadataTarget,
) -> ebe_engine::bundle::Bundled {
    let manifest = ebe_engine::read_manifest(&ws.root).unwrap();
    let into = ws.path(".ebe/bundle/test");
    ebe_engine::bundle::bundle(&ws.root, &manifest, outputs, target, None, &into).unwrap()
}

fn read(path: std::path::PathBuf) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn a_mac_application_for_each_program() {
    let (ws, outputs) = project();
    let bundled = bundle(&ws, &outputs, MetadataTarget::MacOs);
    let app = ws.path(".ebe/bundle/test/The Game.app/Contents");
    assert_eq!(bundled.made[0].1, ws.path(".ebe/bundle/test/The Game.app"));
    assert!(app.join("MacOS/game").is_file());
    let plist = read(app.join("Info.plist"));
    for expected in [
        "<key>CFBundleExecutable</key>\n\t<string>game</string>",
        "<key>CFBundleIdentifier</key>\n\t<string>dev.example.game</string>",
        "<key>CFBundleShortVersionString</key>\n\t<string>1.2.0</string>",
        "<key>CFBundleIconFile</key>\n\t<string>game.icns</string>",
    ] {
        assert!(plist.contains(expected), "{expected} in {plist}");
    }
    let icns = std::fs::read(app.join("Resources/game.icns")).unwrap();
    assert_eq!(&icns[..4], b"icns");
    assert_eq!(u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize, icns.len());
    assert_eq!(read(app.join("Resources/assets/levels/one.txt")), "level one\n");
    // the tool is an application of its own, with the base layer's icon under its own name
    let tool = ws.path(".ebe/bundle/test/The Tool.app/Contents");
    assert!(read(tool.join("Info.plist")).contains("<string>dev.example.tool</string>"));
    assert!(tool.join("Resources/tool.icns").is_file());
    #[cfg(target_os = "macos")]
    {
        let verified = std::process::Command::new("codesign")
            .arg("-v")
            .arg(ws.path(".ebe/bundle/test/The Game.app"))
            .status()
            .unwrap();
        assert!(verified.success());
    }
}

/// An app for the iOS simulator, from a program of this machine: what is checked is the
/// bundle around it. Xcode's `actool` and `codesign` make it, so it is made on a Mac.
#[test]
#[cfg(target_os = "macos")]
fn an_ios_app_for_each_program() {
    let (ws, outputs) = project();
    std::fs::write(
        ws.path("sdl.plist"),
        "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict><key>UIApplicationSceneManifest</key><dict>\
         <key>UIApplicationSupportsMultipleScenes</key><false/></dict><key>FromThePackage</key><string>yes</string>\
         </dict></plist>\n",
    )
    .unwrap();
    // the project's own, as JSON, has the last word
    std::fs::write(
        ws.path("own.plist"),
        "{\"FromThePackage\":\"no\",\"NSCameraUsageDescription\":\"To scan\"}\n",
    )
    .unwrap();
    let manifest =
        format!("{MANIFEST}\n[metadata.ios]\nplist = \"own.plist\"\nmin_os = \"17.0\"\n");
    std::fs::write(ws.path("ebe.toml"), manifest).unwrap();
    let manifest = ebe_engine::read_manifest(&ws.root).unwrap();
    let phone = ebe_engine::bundle::Phone {
        simulator: true,
        minimum: "16.0".into(),
        plists: vec![ws.path("sdl.plist")],
        ..Default::default()
    };
    let into = ws.path(".ebe/bundle/test");
    let bundled = ebe_engine::bundle::bundle(
        &ws.root,
        &manifest,
        &outputs,
        MetadataTarget::Ios,
        Some(&phone),
        &into,
    )
    .unwrap();
    let app = ws.path(".ebe/bundle/test/The Game.app");
    assert_eq!(bundled.made[0].1, app);
    // flat: the program, the plist and the resources side by side
    assert!(app.join("game").is_file());
    assert_eq!(read(app.join("assets/levels/one.txt")), "level one\n");
    assert!(app.join("Assets.car").is_file(), "the icon is a compiled asset catalog");
    let plist = read(app.join("Info.plist"));
    for expected in [
        "<key>CFBundleExecutable</key>\n\t<string>game</string>",
        "<key>CFBundleIdentifier</key>\n\t<string>dev.example.game</string>",
        "<key>MinimumOSVersion</key>\n\t<string>17.0</string>",
        "<key>CFBundleIconName</key>\n\t\t\t<string>AppIcon</string>",
        "<key>UIApplicationSupportsMultipleScenes</key>\n\t\t<false/>",
        "<key>FromThePackage</key>\n\t<string>no</string>",
        "<key>NSCameraUsageDescription</key>\n\t<string>To scan</string>",
        "<string>iPhoneSimulator</string>",
    ] {
        assert!(plist.contains(expected), "{expected} in {plist}");
    }
    assert!(
        read(ws.path(".ebe/bundle/test/The Tool.app/Info.plist"))
            .contains("<string>dev.example.tool</string>")
    );
    let verified = std::process::Command::new("codesign").arg("-v").arg(&app).status().unwrap();
    assert!(verified.success());
}

/// An Android package, from a program of this machine standing in for the app's library:
/// what is checked is the package around it. It takes the Android SDK and a Java kit, and
/// is passed over where they are not installed.
#[test]
fn an_android_package_for_each_program() {
    use ebe_engine::toolchain;
    let (Some(build_tools), Some(platform_jar), Some(java_home)) = (
        toolchain::android_build_tools(),
        toolchain::android_platform_jar(36),
        toolchain::java_home(),
    ) else {
        eprintln!("no Android SDK or no Java kit here: not checked");
        return;
    };
    let (ws, outputs) = project();
    std::fs::create_dir_all(ws.path("java/dev/example")).unwrap();
    std::fs::write(
        ws.path("java/dev/example/Main.java"),
        "package dev.example;\n\npublic class Main extends android.app.Activity {\n}\n",
    )
    .unwrap();
    let manifest = format!(
        "{MANIFEST}\n[metadata.android]\nid = \"dev.example.game\"\nmin_sdk = 30\n\
         permissions = [\"android.permission.INTERNET\"]\n\n[bin.tool.metadata.android]\nid = \"dev.example.tool\"\n"
    );
    std::fs::write(ws.path("ebe.toml"), manifest).unwrap();
    let manifest = ebe_engine::read_manifest(&ws.root).unwrap();
    let phone = ebe_engine::bundle::Phone {
        minimum: "28".into(),
        activity: Some("dev.example.Main".into()),
        java: vec![ws.path("java")],
        build_tools: Some(build_tools.clone()),
        platform_jar: Some(platform_jar),
        java_home: Some(java_home),
        debuggable: true,
        ..Default::default()
    };
    let into = ws.path(".ebe/bundle/test");
    let bundled = ebe_engine::bundle::bundle(
        &ws.root,
        &manifest,
        &outputs,
        MetadataTarget::Android,
        Some(&phone),
        &into,
    )
    .unwrap();
    let apk = ws.path(".ebe/bundle/test/The Game.apk");
    assert_eq!(bundled.made[0].1, apk);
    assert!(ws.path(".ebe/bundle/test/The Tool.apk").is_file());
    // what the SDK's own tool reads from the package
    let aapt2 = build_tools.join(if cfg!(windows) { "aapt2.exe" } else { "aapt2" });
    let dump = |what: &[&str]| {
        let out =
            std::process::Command::new(&aapt2).arg("dump").args(what).arg(&apk).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let badging = dump(&["badging"]);
    for expected in [
        "package: name='dev.example.game' versionCode='10200' versionName='1.2.0'",
        "minSdkVersion:'30'",
        "targetSdkVersion:'36'",
        "uses-permission: name='android.permission.INTERNET'",
        "application-label:'The Game'",
        "launchable-activity: name='dev.example.Main'",
        "application-debuggable",
        "native-code: 'arm64-v8a'",
        "application-icon-640:'res/mipmap-xxxhdpi-v4/ic_launcher.png'",
    ] {
        assert!(badging.contains(expected), "{expected} in {badging}");
    }
    // the program as the library the activity loads, the Java code, the resources
    let files = String::from_utf8_lossy(
        &std::process::Command::new(build_tools.join(if cfg!(windows) {
            "zipalign.exe"
        } else {
            "zipalign"
        }))
        .args(["-c", "-v", "-P", "16", "4"])
        .arg(&apk)
        .output()
        .unwrap()
        .stdout,
    )
    .into_owned();
    for expected in [
        "lib/arm64-v8a/libmain.so",
        "classes.dex",
        "assets/assets/levels/one.txt",
        "Verification succes",
    ] {
        assert!(files.contains(expected), "{expected} in {files}");
    }
}

#[test]
fn a_program_without_an_app_around_it_is_not_bundled_for_a_phone() {
    let (ws, outputs) = project();
    let manifest = ebe_engine::read_manifest(&ws.root).unwrap();
    let into = ws.path(".ebe/bundle/test");
    let error =
        ebe_engine::bundle::bundle(&ws.root, &manifest, &outputs, MetadataTarget::Ios, None, &into)
            .unwrap_err();
    assert!(error.contains("a program for iOS and not an app"), "{error}");
}

#[test]
fn a_linux_tree_with_desktop_entries() {
    let (ws, outputs) = project();
    let bundled = bundle(&ws, &outputs, MetadataTarget::Linux);
    let tree = ws.path(".ebe/bundle/test/game");
    assert_eq!(bundled.made[0].1, tree);
    assert!(tree.join("bin/game").is_file() && tree.join("bin/tool").is_file());
    let entry = read(tree.join("share/applications/dev.example.game.desktop"));
    assert_eq!(
        entry,
        "[Desktop Entry]\nType=Application\nVersion=1.5\nName=The Game\nComment=Push rocks\nExec=game\n\
         Icon=dev.example.game\nTerminal=false\nCategories=Game;\nStartupWMClass=dev.example.game\n"
    );
    // a console program is started in a terminal
    assert!(
        read(tree.join("share/applications/dev.example.tool.desktop")).contains("Terminal=true")
    );
    for size in [16, 32, 48, 64, 128, 256, 512] {
        let icon =
            tree.join(format!("share/icons/hicolor/{size}x{size}/apps/dev.example.game.png"));
        let bytes = std::fs::read(&icon).unwrap();
        assert_eq!(ebe_engine::metadata::png_size(&bytes), Some((size, size)));
    }
    assert_eq!(read(tree.join("share/game/assets/levels/one.txt")), "level one\n");
    // and an AppDir for each program, for `appimagetool`
    let app = ws.path(".ebe/bundle/test/The Game.AppDir");
    assert!(bundled.made.iter().any(|(name, path)| name == "game" && *path == app));
    assert!(app.join("usr/bin/game").is_file());
    assert_eq!(read(app.join("dev.example.game.desktop")), entry);
    assert_eq!(read(app.join("usr/share/applications/dev.example.game.desktop")), entry);
    let top = std::fs::read(app.join("dev.example.game.png")).unwrap();
    assert_eq!(ebe_engine::metadata::png_size(&top), Some((256, 256)));
    assert_eq!(read(app.join("usr/share/game/assets/levels/one.txt")), "level one\n");
    #[cfg(unix)]
    {
        assert_eq!(
            std::fs::read_link(app.join("AppRun")).unwrap(),
            std::path::Path::new("usr/bin/game")
        );
        assert_eq!(
            std::fs::read_link(app.join(".DirIcon")).unwrap(),
            std::path::Path::new("dev.example.game.png")
        );
        assert!(app.join("AppRun").is_file());
    }
    assert!(ws.path(".ebe/bundle/test/The Tool.AppDir/usr/bin/tool").is_file());
}

#[test]
fn a_windows_directory() {
    let (ws, outputs) = project();
    bundle(&ws, &outputs, MetadataTarget::Windows);
    let dir = ws.path(".ebe/bundle/test/game");
    let exe = outputs[0].1.file_name().unwrap();
    assert!(dir.join(exe).is_file());
    assert_eq!(read(dir.join("assets/levels/one.txt")), "level one\n");
    // and the directory as a zip archive, the same each time
    let archive = ws.path(".ebe/bundle/test/game.zip");
    let bytes = std::fs::read(&archive).unwrap();
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], &[0x50, 0x4b, 0x05, 0x06]);
    // the two programs and the level
    assert_eq!(u16::from_le_bytes([bytes[end + 10], bytes[end + 11]]), 3);
    assert!(bytes.windows(26).any(|w| w == b"game/assets/levels/one.txt"));
    bundle(&ws, &outputs, MetadataTarget::Windows);
    assert_eq!(std::fs::read(&archive).unwrap(), bytes);
    if let Ok(tested) = std::process::Command::new("unzip").arg("-tq").arg(&archive).output() {
        assert!(tested.status.success(), "{}", String::from_utf8_lossy(&tested.stdout));
    }
}

#[test]
fn bundling_again_replaces_what_is_stale() {
    let (ws, outputs) = project();
    bundle(&ws, &outputs, MetadataTarget::MacOs);
    let stale = ws.path(".ebe/bundle/test/The Game.app/Contents/Resources/assets/old.txt");
    std::fs::write(&stale, "old").unwrap();
    bundle(&ws, &outputs, MetadataTarget::MacOs);
    assert!(!stale.exists());
}

#[test]
fn a_page_directory_for_the_browser() {
    let (ws, _) = project();
    // what `ebe build --target wasm32-emscripten` leaves, standing in for a real build
    let web = ws.path(".ebe/web/dev");
    std::fs::create_dir_all(&web).unwrap();
    for (file, text) in [("game.html", "<html></html>"), ("game.js", "js"), ("game.wasm", "wasm")] {
        std::fs::write(web.join(file), text).unwrap();
    }
    let outputs = vec![("game".to_string(), web.join("game.html"))];
    bundle(&ws, &outputs, MetadataTarget::Emscripten);
    let dir = ws.path(".ebe/bundle/test/game");
    assert_eq!(read(dir.join("index.html")), "<html></html>");
    assert_eq!(read(dir.join("game.js")), "js");
    assert!(dir.join("game.wasm").is_file() && !dir.join("game.data").exists());
    let icon = std::fs::read(dir.join("game-icon.png")).unwrap();
    assert_eq!(ebe_engine::metadata::png_size(&icon), Some((192, 192)));
    assert_eq!(read(dir.join("assets/levels/one.txt")), "level one\n");
}
