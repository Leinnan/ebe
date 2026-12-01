//! `vendor/iroh`: iroh's C library, built from Rust source, under a safe API like the Rust
//! crate's.
//!
//! The tests that build a program with the package are ignored: the first build compiles
//! iroh with cargo, which takes a minute or more. Run them with a shared target directory:
//! `EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe-engine --test iroh -- --ignored`
//! (`just test-vendor` does). They talk over loopback with relays and discovery off, so they
//! need no internet; `EBE_NET_TESTS=1` adds one that goes through iroh's public relays.

mod common;

use std::path::PathBuf;

use common::{Workspace, run_workspace};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// The names of the functions `irohnet.h` declares: a line with the name followed by ` (`.
fn header_functions() -> Vec<String> {
    let header = read("vendor/iroh/native/iroh-c-ffi/irohnet.h");
    let mut names: Vec<String> = header
        .lines()
        .filter_map(|line| line.split_once(" ("))
        .map(|(name, _)| name)
        .filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .map(str::to_string)
        .collect();
    names.sort();
    names
}

/// The functions `iroh::sys` declares.
fn bound_functions() -> Vec<String> {
    let sys = read("vendor/iroh/src/sys/sys.ebe");
    let mut names: Vec<String> = sys
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub fn "))
        .filter_map(|rest| rest.split_once('('))
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn every_function_of_the_header_is_declared() {
    let header = header_functions();
    assert!(header.len() >= 80, "{header:?}");
    assert_eq!(bound_functions(), header);
}

/// A manifest for a program that depends on the iroh package.
fn manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\n\n[dependencies]\niroh = {{ path = '{}' }}\n", repo("vendor/iroh").display())
}

/// The structs of `iroh::sys`, with their fields, as C names them.
const STRUCTS: &[(&str, &[&str])] = &[
    ("Vec_uint8_t", &["ptr", "len", "cap"]),
    ("slice_ref_uint8_t", &["ptr", "len"]),
    ("slice_mut_uint8_t", &["ptr", "len"]),
    ("PublicKey_t", &["key"]),
    ("Vec_Url_ptr_t", &["ptr", "len", "cap"]),
    ("Vec_SocketAddr_ptr_t", &["ptr", "len", "cap"]),
    ("EndpointAddr_t", &["id", "relay_urls", "ip_addrs"]),
    ("Vec_Vec_uint8_t", &["ptr", "len", "cap"]),
    ("EndpointConfig_t", &["relay_mode", "discovery_cfg", "alpn_protocols", "secret_key"]),
];

/// The structs of `iroh::sys` have the sizes, alignments and field offsets C gives them.
#[test]
#[ignore = "builds iroh with cargo"]
fn the_structs_are_laid_out_as_in_c() {
    let mut c = String::from("#include <stdio.h>\n#include <stddef.h>\n#include \"irohnet.h\"\nint main(void) {\n");
    let mut e = String::from("use core::alloc;\nuse iroh::sys;\n\nfn main() {\n    unchecked {\n");
    for (name, fields) in STRUCTS {
        c.push_str(&format!("    printf(\"{name} %zu %zu\\n\", sizeof({name}), _Alignof({name}));\n"));
        e.push_str(&format!("        println(\"{name} {{}} {{}}\", size_of::<sys::{name}>(), align_of::<sys::{name}>());\n"));
        e.push_str(&format!("        let p = alloc::<sys::{name}>(1);\n"));
        for field in *fields {
            c.push_str(&format!("    printf(\"{name}.{field} %zu\\n\", offsetof({name}, {field}));\n"));
            e.push_str(&format!("        println(\"{name}.{field} {{}}\", (&(*p).{field}) as *u8 as usize - p as usize);\n"));
        }
    }
    c.push_str("    return 0;\n}\n");
    e.push_str("    }\n}\n");

    let dir = std::env::temp_dir().join(format!("ebe-iroh-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, c).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let out = std::process::Command::new(compiler)
        .arg("-I")
        .arg(repo("vendor/iroh/native/iroh-c-ffi"))
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let ws = Workspace::with_manifest(&manifest("layout"), &[("src/main.ebe", &e)]);
    let ebe = run_workspace(&ws);
    assert_eq!(ebe.code, 0, "{}", ebe.stderr);
    assert_eq!(ebe.stdout, c);
}
