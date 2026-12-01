fn main() {
    // include_dir embeds files from outside the crate, including newly added modules.
    println!("cargo:rerun-if-changed=../../core");
}
