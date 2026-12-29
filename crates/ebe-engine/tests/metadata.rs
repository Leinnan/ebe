//! `[metadata]` in `ebe.toml`, as the programs see it through `core::app`, and what is wrong
//! with it.

mod common;

use common::{Workspace, render};

fn png(side: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(side, side, image::Rgba([200, 100, 50, 255]));
    let mut out = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn stdout(exe: &std::path::Path) -> String {
    let out = std::process::Command::new(exe).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const SHOW: &str = "use core::app;\n\
    fn main() {\n\
        let icon = match app::icon_png() { Some(png) => format(\"{}px\", png[19] as i32 + png[18] as i32 * 256), None => \"none\".to_string() };\n\
        println(\"{} {} {} {}\", app::name(), app::id(), app::version(), icon);\n\
    }\n";

#[test]
fn each_program_is_told_its_own_metadata() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\nversion = \"1.0.0\"\n\n\
         [metadata]\nname = \"The Game\"\nicon = \"icon.png\"\n\n\
         [bin.tool]\npackage = \"tool\"\n\n\
         [bin.tool.metadata]\nname = \"The Tool\"\nid = \"dev.example.tool\"\nversion = \"2.1\"\n",
        &[("src/main.ebe", SHOW), ("src/tool/tool.ebe", SHOW)],
    );
    std::fs::write(ws.path("icon.png"), png(512)).unwrap();
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.error.is_none(), "{}", render(&ws.root, &result));
    // the icon is given at 256 pixels: what a window shows
    assert_eq!(stdout(&result.outputs[0].1), "The Game game 1.0.0 256px\n");
    assert_eq!(stdout(&result.outputs[1].1), "The Tool dev.example.tool 2.1 256px\n");

    // changing the manifest or the icon is seen by the next build
    ws.write(
        "ebe.toml",
        "[package]\nname = \"game\"\nversion = \"1.0.1\"\n\n[bin.tool]\npackage = \"tool\"\n",
    );
    let result = engine.build();
    assert_eq!(stdout(&result.outputs[0].1), "game game 1.0.1 none\n");
}

#[test]
fn a_smaller_icon_is_given_as_it_is_and_changes_are_seen() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\n\n[metadata]\nicon = \"icon.png\"\n",
        &[("src/main.ebe", SHOW)],
    );
    std::fs::write(ws.path("icon.png"), png(256)).unwrap();
    let engine = ws.engine();
    assert_eq!(stdout(engine.build().output.as_ref().unwrap()), "game game 0.0.0 256px\n");
    std::fs::write(ws.path("icon.png"), png(1024)).unwrap();
    let result = engine.build();
    assert_eq!(stdout(result.output.as_ref().unwrap()), "game game 0.0.0 256px\n");
    // Both source icons need smaller sizes for Windows executable resources.
    let kept = std::fs::read_dir(ws.path(".ebe/build/app")).unwrap().count();
    assert_eq!(kept, if cfg!(windows) { 2 } else { 1 });
}

#[test]
fn mistakes_in_metadata_stop_the_build_in_ebe_toml() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\n\n[metadata]\nicon = \"small.png\"\nid = \"not ok\"\n\n\
         [metadata.windows]\nwindows_subsystem = \"gui\"\n",
        &[("src/main.ebe", "fn main() {}\n")],
    );
    std::fs::write(ws.path("small.png"), png(64)).unwrap();
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_none());
    let text = render(&ws.root, &result);
    assert!(
        text.contains("ebe.toml:1: Error: the icon `small.png` in `[metadata]` is 64x64 pixels"),
        "{text}"
    );
    assert!(text.contains("the id `not ok` in `[metadata]` may only have letters"), "{text}");

    // a field that does not exist is an error of the manifest itself
    ws.write("ebe.toml", "[package]\nname = \"game\"\n\n[metadata]\nicno = \"x.png\"\n");
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("unknown field `icno`"), "{text}");
}

#[test]
fn a_program_gets_its_own_directories_from_its_metadata() {
    let show = "use core::app;\n\
        fn main() {\n\
            let dirs = app::project_dirs().unwrap();\n\
            println(\"{:?} {}\", app::organization(), dirs.project_path());\n\
        }\n";
    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\n\n[metadata]\nname = \"Example Game\"\nid = \"dev.example.game\"\n\
         organization = \"Example Co\"\n",
        &[("src/main.ebe", show)],
    );
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.error.is_none(), "{}", render(&ws.root, &result));
    let path = if cfg!(target_os = "macos") {
        "dev.example.game"
    } else if cfg!(windows) {
        "Example Co\\Example Game"
    } else {
        "examplegame"
    };
    assert_eq!(stdout(result.output.as_ref().unwrap()), format!("Some(\"Example Co\") {path}\n"));

    // without an organization, Windows has the name alone
    ws.write("ebe.toml", "[package]\nname = \"game\"\n\n[metadata]\nname = \"Example Game\"\nid = \"dev.example.game\"\n");
    let path = if cfg!(windows) { "Example Game" } else { path };
    assert_eq!(stdout(engine.build().output.as_ref().unwrap()), format!("None {path}\n"));

    // it names a folder
    ws.write("ebe.toml", "[package]\nname = \"game\"\n\n[metadata]\norganization = \"A/B\"\n");
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("the organization `A/B` in `[metadata]` names a folder"), "{text}");
}

#[test]
fn only_the_core_library_reads_metadata_through_builtins() {
    let ws = Workspace::single("fn main() { println(\"{}\", app_name()); }\n");
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("`app_name` is for the core library; call `core::app::name()`"),
        "{text}"
    );
}

/// The resources and the subsystem of the `.exe`, read back with `object`. Runs on Windows.
#[cfg(windows)]
#[test]
fn a_windows_program_carries_its_icon_version_and_subsystem() {
    use object::pe::{IMAGE_SUBSYSTEM_WINDOWS_GUI, RT_GROUP_ICON, RT_ICON, RT_VERSION};
    use object::read::pe::{PeFile64, ResourceDirectoryEntryData, ResourceNameOrId};

    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\nversion = \"1.2.3\"\n\n[metadata]\nicon = \"icon.png\"\n\
         description = \"A game\"\nwindows_subsystem = \"gui\"\n",
        &[("src/main.ebe", "fn main() {}\n")],
    );
    std::fs::write(ws.path("icon.png"), png(512)).unwrap();
    let result = ws.engine().build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let bytes = std::fs::read(&exe).unwrap();
    let pe = PeFile64::parse(&*bytes).unwrap();
    assert_eq!(
        pe.nt_headers().optional_header.subsystem.get(object::LittleEndian),
        IMAGE_SUBSYSTEM_WINDOWS_GUI
    );
    let resources =
        pe.data_directories().resource_directory(&*bytes, &pe.section_table()).unwrap().unwrap();
    let root = resources.root().unwrap();
    let mut kinds = Vec::new();
    let mut group_names = Vec::new();
    for entry in root.entries {
        let ResourceNameOrId::Id(kind) = entry.name_or_id() else { continue };
        kinds.push(kind);
        if kind == RT_GROUP_ICON
            && let ResourceDirectoryEntryData::Table(table) = entry.data(resources).unwrap()
        {
            for name in table.entries {
                if let ResourceNameOrId::Name(name) = name.name_or_id() {
                    group_names.push(name.to_string_lossy(resources).unwrap());
                }
            }
        }
    }
    for wanted in [RT_ICON, RT_GROUP_ICON, RT_VERSION] {
        assert!(kinds.contains(&wanted), "{wanted} in {kinds:?}");
    }
    assert_eq!(group_names, ["GLFW_ICON"]);
}
