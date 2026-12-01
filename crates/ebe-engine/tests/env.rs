//! `core::env`: what a test inside the program cannot check, the environment the program is
//! given, the system it was built for, and its name. The rest is tested in
//! `core/env/env_test.ebe`.

mod common;

use common::run;

#[test]
fn the_environment() {
    let out = run(
        r#"
use core::env;
use core::io;

fn main() -> Result<(), io::Error> {
    println("{} {}", env::OS, env::ARCH);
    println("{}", env::var("EBE_TEST_VALUE"));
    println("{} {}", env::has_var("EBE_TEST_VALUE"), env::has_var("EBE_NOT_SET_ANYWHERE"));
    let all = env::vars();
    let mut found = false;
    for (name, value) in &all {
        if name.as_str() == "EBE_TEST_VALUE" {
            found = value.as_str() == "from the environment";
        }
    }
    println("vars has it: {}", found);
    println("exe {}", env::current_exe()?.file_name());
    Ok(())
}
"#,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    let os = if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };
    let exe = format!("app{}", std::env::consts::EXE_SUFFIX);
    let expected = format!(
        "{os} {arch}
Some(from the environment)
true false
vars has it: true
exe Some({exe})
"
    );
    assert_eq!(out.stdout, expected);
}
