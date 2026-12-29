//! Windows resources, written as a `.res` file, which the linker (`link.exe`, `lld-link`)
//! takes as it is: the icon of the program and its version information. No resource
//! compiler is needed.
//!
//! The icon group is named `GLFW_ICON`. Named resources come before numbered ones, so it is
//! the first group, which Explorer shows and SDL uses for its windows; GLFW (and raylib on
//! it) loads it by that name.

use crate::metadata::Metadata;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
/// English (United States), what resource compilers use unless told otherwise.
const LANGUAGE: u16 = 0x0409;
/// `MOVEABLE | PURE | DISCARDABLE`, as resource compilers mark icons and groups.
const MOVEABLE_PURE_DISCARDABLE: u16 = 0x1030;
const MOVEABLE_DISCARDABLE: u16 = 0x1010;
const MOVEABLE_PURE: u16 = 0x0030;

pub const ICON_GROUP_NAME: &str = "GLFW_ICON";

enum Id<'a> {
    Number(u16),
    Name(&'a str),
}

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn pad4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn id_bytes(id: &Id) -> Vec<u8> {
    match id {
        Id::Number(n) => [0xFFFFu16, *n].into_iter().flat_map(u16::to_le_bytes).collect(),
        Id::Name(name) => utf16z(&name.to_uppercase()),
    }
}

/// One resource: its header, then its data, each ending on a four-byte boundary.
fn resource(out: &mut Vec<u8>, kind: Id, name: Id, flags: u16, data: &[u8]) {
    let mut ids = id_bytes(&kind);
    ids.extend(id_bytes(&name));
    pad4(&mut ids);
    let header_size = 8 + ids.len() + 16;
    out.extend((data.len() as u32).to_le_bytes());
    out.extend((header_size as u32).to_le_bytes());
    out.extend(ids);
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(flags.to_le_bytes());
    out.extend(LANGUAGE.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend_from_slice(data);
    pad4(out);
}

/// A block of version information: its length, the length of its value, whether the value
/// is text, its key, the value and the blocks under it.
fn block(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend(value_len.to_le_bytes());
    out.extend(u16::from(text).to_le_bytes());
    out.extend(utf16z(key));
    pad4(&mut out);
    out.extend_from_slice(value);
    for child in children {
        pad4(&mut out);
        out.extend_from_slice(child);
    }
    let len = out.len() as u16;
    out[..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn text_block(key: &str, value: &str) -> Vec<u8> {
    let value_bytes = utf16z(value);
    block(key, &value_bytes, (value_bytes.len() / 2) as u16, true, &[])
}

/// `VS_VERSIONINFO`, which Explorer shows under Properties, Details.
fn version_info(meta: &Metadata, exe: &str) -> Vec<u8> {
    let [a, b, c, d] = meta.version_numbers();
    let ms = (u32::from(a) << 16) | u32::from(b);
    let ls = (u32::from(c) << 16) | u32::from(d);
    let fixed: Vec<u8> = [
        0xFEEF04BD, // signature
        0x0001_0000,
        ms,
        ls,
        ms,
        ls,
        0x3F,        // flags that are valid
        0,           // flags
        0x0004_0004, // VOS_NT_WINDOWS32
        1,           // VFT_APP
        0,
        0,
        0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let mut strings = vec![
        text_block("FileDescription", meta.description.as_deref().unwrap_or(&meta.name)),
        text_block("FileVersion", &meta.version),
        text_block("InternalName", exe.trim_end_matches(".exe")),
        text_block("OriginalFilename", exe),
        text_block("ProductName", &meta.name),
        text_block("ProductVersion", &meta.version),
    ];
    if let Some(copyright) = &meta.copyright {
        strings.push(text_block("LegalCopyright", copyright));
    }
    if let Some(organization) = &meta.organization {
        strings.insert(0, text_block("CompanyName", organization));
    }
    let table = block("040904B0", &[], 0, true, &strings);
    let string_info = block("StringFileInfo", &[], 0, true, &[table]);
    let translation: Vec<u8> = [LANGUAGE, 1200].into_iter().flat_map(u16::to_le_bytes).collect();
    let var = block("Translation", &translation, 4, false, &[]);
    let var_info = block("VarFileInfo", &[], 0, true, &[var]);
    block("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[string_info, var_info])
}

/// The `.res` file of a program called `exe` (`game.exe`): its icon, from square PNGs by
/// size, and its version information.
pub fn write(meta: &Metadata, exe: &str, icons: &[(u32, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    // every .res file starts with an empty resource
    resource(&mut out, Id::Number(0), Id::Number(0), 0, &[]);
    if !icons.is_empty() {
        for (i, (_, png)) in icons.iter().enumerate() {
            resource(
                &mut out,
                Id::Number(RT_ICON),
                Id::Number(i as u16 + 1),
                MOVEABLE_DISCARDABLE,
                png,
            );
        }
        let group = super::ico::group(icons, 1);
        resource(
            &mut out,
            Id::Number(RT_GROUP_ICON),
            Id::Name(ICON_GROUP_NAME),
            MOVEABLE_PURE_DISCARDABLE,
            &group,
        );
    }
    resource(
        &mut out,
        Id::Number(RT_VERSION),
        Id::Number(1),
        MOVEABLE_PURE,
        &version_info(meta, exe),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::Subsystem;

    pub(crate) fn meta() -> Metadata {
        Metadata {
            name: "The Game".into(),
            id: "game".into(),
            version: "1.2.3".into(),
            description: Some("A game".into()),
            copyright: Some("(c) 2026".into()),
            organization: None,
            icon: None,
            categories: Vec::new(),
            resources: Vec::new(),
            windows_subsystem: Subsystem::Gui,
            orientations: Vec::new(),
            ios: Default::default(),
            android: Default::default(),
        }
    }

    #[test]
    fn the_organization_is_the_company() {
        let text = |res: &[u8]| {
            String::from_utf16_lossy(
                &res.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>(),
            )
        };
        let without = version_info(&meta(), "game.exe");
        assert!(!text(&without).contains("CompanyName"));
        let with = version_info(
            &Metadata { organization: Some("Example Co".into()), ..meta() },
            "game.exe",
        );
        assert!(
            text(&with).contains("CompanyName") && text(&with).contains("Example Co"),
            "{}",
            text(&with)
        );
    }

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    /// The type, name and data of each resource in a `.res` file.
    fn resources(res: &[u8]) -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < res.len() {
            let data_size = u32_at(res, at) as usize;
            let header_size = u32_at(res, at + 4) as usize;
            let ids = &res[at + 8..at + header_size - 16];
            let id_len = |b: &[u8]| {
                if b[..2] == [0xFF, 0xFF] {
                    4
                } else {
                    b.chunks(2).position(|c| c == [0, 0]).unwrap() * 2 + 2
                }
            };
            let kind = ids[..id_len(ids)].to_vec();
            let rest = &ids[kind.len()..];
            let name = rest[..id_len(rest)].to_vec();
            let data = res[at + header_size..at + header_size + data_size].to_vec();
            out.push((kind, name, data));
            at += header_size + data_size;
            at = at.next_multiple_of(4);
        }
        assert_eq!(at, res.len());
        out
    }

    #[test]
    fn icons_their_group_and_the_version() {
        let res = write(&meta(), "game.exe", &[(16, b"png16"), (256, b"png256!")]);
        let found = resources(&res);
        assert_eq!(found.len(), 5);
        assert_eq!(found[0].2.len(), 0);
        assert_eq!(found[1].0, [0xFF, 0xFF, 3, 0]);
        assert_eq!(found[1].1, [0xFF, 0xFF, 1, 0]);
        assert_eq!(found[2].2, b"png256!");
        assert_eq!(found[3].0, [0xFF, 0xFF, 14, 0]);
        assert_eq!(found[3].1, utf16z("GLFW_ICON"));
        assert_eq!(found[4].0, [0xFF, 0xFF, 16, 0]);
        let version = &found[4].2;
        assert_eq!(u16::from_le_bytes([version[0], version[1]]) as usize, version.len());
        let text: String = version.chunks(2).map(|c| char::from(c[0])).collect();
        for expected in [
            "VS_VERSION_INFO",
            "FileDescription",
            "A game",
            "1.2.3",
            "ProductName",
            "The Game",
            "LegalCopyright",
            "game.exe",
        ] {
            assert!(text.contains(expected), "{expected} in {text:?}");
        }
        // the fixed part: signature, then the file version 1.2.3.0
        let fixed = 6 + utf16z("VS_VERSION_INFO").len();
        let fixed = fixed.next_multiple_of(4);
        assert_eq!(u32_at(version, fixed), 0xFEEF04BD);
        assert_eq!(u32_at(version, fixed + 8), (1 << 16) | 2);
        assert_eq!(u32_at(version, fixed + 12), 3 << 16);
    }

    #[test]
    fn without_an_icon_only_the_version() {
        let found = resources(&write(&meta(), "game.exe", &[]));
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].0, [0xFF, 0xFF, 16, 0]);
    }
}

/// Links a Windows program with the resources, with LLVM's tools if they are found, and
/// reads the resources back out of it. Not run by default: it needs `clang`, `lld-link`
/// and `llvm-readobj` (`EBE_LLVM_BIN` names a directory of them).
#[cfg(test)]
mod linked {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn tool(name: &str) -> PathBuf {
        let dirs = std::env::var("EBE_LLVM_BIN").into_iter().chain([
            "/opt/homebrew/opt/llvm@22/bin".to_string(),
            "/opt/homebrew/opt/lld@20/bin".to_string(),
            "/opt/homebrew/opt/lld/bin".to_string(),
            "/usr/bin".to_string(),
        ]);
        dirs.map(|d| PathBuf::from(d).join(name))
            .find(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from(name))
    }

    #[test]
    #[ignore = "needs clang, lld-link and llvm-readobj"]
    fn a_linked_program_carries_the_icon_and_version() {
        let dir = std::env::temp_dir().join(format!("ebe-winres-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.c"), "int mainCRTStartup(void) { return 0; }\n").unwrap();
        let ok = |c: &mut Command| {
            let out = c.output().unwrap_or_else(|e| panic!("{c:?}: {e}"));
            assert!(out.status.success(), "{c:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        ok(Command::new(tool("clang"))
            .args(["--target=x86_64-pc-windows-msvc", "-c", "main.c", "-o", "main.obj"])
            .current_dir(&dir));
        let png = |side: u32| {
            let image = image::RgbaImage::from_pixel(side, side, image::Rgba([1, 2, 3, 255]));
            let mut out = Vec::new();
            image.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        let (small, large) = (png(16), png(256));
        let res = write(&tests::meta(), "game.exe", &[(16, &small), (256, &large)]);
        std::fs::write(dir.join("app.res"), res).unwrap();
        ok(Command::new(tool("lld-link"))
            .args([
                "/nodefaultlib",
                "/entry:mainCRTStartup",
                "/subsystem:windows",
                "/out:game.exe",
                "main.obj",
                "app.res",
            ])
            .current_dir(&dir));
        let dump = ok(Command::new(tool("llvm-readobj"))
            .args(["--coff-resources", "game.exe"])
            .current_dir(&dir));
        for expected in [
            "Type: ICON (ID 3)",
            "Type: GROUP_ICON (ID 14)",
            "Name: GLFW_ICON",
            "Type: VERSIONINFO (ID 16)",
        ] {
            assert!(dump.contains(expected), "{expected} in\n{dump}");
        }
        let headers = ok(Command::new(tool("llvm-readobj"))
            .args(["--file-headers", "game.exe"])
            .current_dir(&dir));
        assert!(headers.contains("IMAGE_SUBSYSTEM_WINDOWS_GUI"), "{headers}");

        // the version information is what a resource compiler makes of the same script
        std::fs::write(
            dir.join("same.rc"),
            "1 VERSIONINFO\nFILEVERSION 1,2,3,0\nPRODUCTVERSION 1,2,3,0\nFILEFLAGSMASK 0x3f\nFILEOS 0x40004\nFILETYPE 1\n\
             BEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  BLOCK \"040904B0\"\n  BEGIN\n\
             VALUE \"FileDescription\", \"A game\\0\"\n VALUE \"FileVersion\", \"1.2.3\\0\"\n\
             VALUE \"InternalName\", \"game\\0\"\n VALUE \"OriginalFilename\", \"game.exe\\0\"\n\
             VALUE \"ProductName\", \"The Game\\0\"\n VALUE \"ProductVersion\", \"1.2.3\\0\"\n\
             VALUE \"LegalCopyright\", \"(c) 2026\\0\"\n  END\n END\n\
             BLOCK \"VarFileInfo\"\n BEGIN\n  VALUE \"Translation\", 0x409, 1200\n END\nEND\n",
        )
        .unwrap();
        ok(Command::new(tool("llvm-rc")).args(["/fo", "same.res", "same.rc"]).current_dir(&dir));
        ok(Command::new(tool("lld-link"))
            .args([
                "/nodefaultlib",
                "/entry:mainCRTStartup",
                "/subsystem:windows",
                "/out:same.exe",
                "main.obj",
                "same.res",
            ])
            .current_dir(&dir));
        let version = |exe: &str| {
            let dump = ok(Command::new(tool("llvm-readobj"))
                .args(["--coff-resources", exe])
                .current_dir(&dir));
            let start = dump.find("VERSIONINFO").expect("version resource");
            let data: String = dump[start..]
                .lines()
                .filter(|l| {
                    let l = l.trim_start();
                    l.len() > 6 && l[..4].chars().all(|c| c.is_ascii_hexdigit()) && &l[4..6] == ": "
                })
                .map(|l| l.split('|').next().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            data
        };
        assert_eq!(version("game.exe"), version("same.exe"));

        // and the icon is what it makes of an .ico of the same images
        std::fs::write(dir.join("app.ico"), crate::app::ico::write(&[(16, &small), (256, &large)]))
            .unwrap();
        std::fs::write(dir.join("icon.rc"), "GLFW_ICON ICON \"app.ico\"\n").unwrap();
        ok(Command::new(tool("llvm-rc")).args(["/fo", "icon.res", "icon.rc"]).current_dir(&dir));
        ok(Command::new(tool("lld-link"))
            .args([
                "/nodefaultlib",
                "/entry:mainCRTStartup",
                "/subsystem:windows",
                "/out:icon.exe",
                "main.obj",
                "icon.res",
            ])
            .current_dir(&dir));
        let group = |exe: &str| {
            let dump = ok(Command::new(tool("llvm-readobj"))
                .args(["--coff-resources", exe])
                .current_dir(&dir));
            let start = dump.find("GROUP_ICON").expect("icon group");
            let end = dump[start..].find("VERSIONINFO").map_or(dump.len(), |e| start + e);
            dump[start..end]
                .lines()
                .map(str::trim_start)
                .filter(|l| {
                    l.len() > 6 && l[..4].chars().all(|c| c.is_ascii_hexdigit()) && &l[4..6] == ": "
                })
                .map(|l| l.split('|').next().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(!group("game.exe").is_empty());
        assert_eq!(group("game.exe"), group("icon.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
