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

fn bundle(ws: &Workspace, outputs: &[(String, std::path::PathBuf)], target: MetadataTarget) -> ebe_engine::bundle::Bundled {
    let manifest = ebe_engine::read_manifest(&ws.root).unwrap();
    let into = ws.path(".ebe/bundle/test");
    ebe_engine::bundle::bundle(&ws.root, &manifest, outputs, target, &into).unwrap()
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
        let verified = std::process::Command::new("codesign").arg("-v").arg(ws.path(".ebe/bundle/test/The Game.app")).status().unwrap();
        assert!(verified.success());
    }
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
    assert!(read(tree.join("share/applications/dev.example.tool.desktop")).contains("Terminal=true"));
    for size in [16, 32, 48, 64, 128, 256, 512] {
        let icon = tree.join(format!("share/icons/hicolor/{size}x{size}/apps/dev.example.game.png"));
        let bytes = std::fs::read(&icon).unwrap();
        assert_eq!(ebe_engine::metadata::png_size(&bytes), Some((size, size)));
    }
    assert_eq!(read(tree.join("share/game/assets/levels/one.txt")), "level one\n");
}

#[test]
fn a_windows_directory() {
    let (ws, outputs) = project();
    bundle(&ws, &outputs, MetadataTarget::Windows);
    let dir = ws.path(".ebe/bundle/test/game");
    let exe = outputs[0].1.file_name().unwrap();
    assert!(dir.join(exe).is_file());
    assert_eq!(read(dir.join("assets/levels/one.txt")), "level one\n");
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
