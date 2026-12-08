fn main() {
    // include_dir embeds files from outside the crate, including newly added modules.
    println!("cargo:rerun-if-changed=../../core");
    // A compiler built from a checkout takes `vendor = true` packages from the checkout's
    // `vendor` directory (see `src/vendor.rs`); one built for distribution (`EBE_DIST` set)
    // finds them beside its installed binary instead, and carries no path of the build
    // machine.
    println!("cargo:rerun-if-env-changed=EBE_DIST");
    let dist = std::env::var_os("EBE_DIST").is_some_and(|v| !v.is_empty());
    let manifest_dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest_dir.join("..").join("..").join("vendor");
    if !dist && vendor.is_dir() {
        let vendor = std::fs::canonicalize(&vendor).unwrap_or(vendor);
        let vendor = vendor.to_string_lossy();
        // without Windows' `\\?\` prefix, which `Path::starts_with` and messages trip on
        let vendor = vendor.strip_prefix(r"\\?\").unwrap_or(&vendor);
        println!("cargo:rustc-env=EBE_REPO_VENDOR={vendor}");
    }
}
