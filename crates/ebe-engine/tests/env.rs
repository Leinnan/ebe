//! `core::env`: what a test inside the program cannot check, the environment the program is
//! given, the system it was built for, and its name. The rest is tested in
//! `core/env/env_test.ebe`.

mod common;

use common::run;

#[test]
fn the_environment() {
    let out = run(r#"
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
"#);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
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

/// The user's directories on Linux come from `user-dirs.dirs` in the config directory, which
/// a test inside `core::env` cannot write (`core::fs` is built on `core::env`). On macOS
/// they are fixed under the home directory; Windows asks the system, whatever `HOME` says.
#[cfg(not(windows))]
#[test]
fn the_user_directories_follow_user_dirs_dirs() {
    let out = run(r#"
use core::env;
use core::fs;
use core::io;
use core::path::{Path, PathBuf};
use core::process;

/// `dir` without `home` in front, `-` for none.
fn shown(dir: Option<PathBuf>, home: Path) -> String {
    match dir {
        Some(dir) => match dir.as_path().strip_prefix(home) {
            Some(inside) => String::from(inside.as_str()),
            None => dir.into_string(),
        },
        None => String::from("-"),
    }
}

fn main() -> Result<(), io::Error> {
    let home = env::temp_dir().join(format("ebe-user-dirs-{}", process::id()));
    let config = home.join("config");
    fs::create_dir_all(config.as_path())?;
    fs::write(config.join("user-dirs.dirs"), "XDG_DOWNLOAD_DIR=\"$HOME/Incoming\"\nXDG_MUSIC_DIR=\"/srv/music\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n".bytes())?;
    unchecked {
        env::set_var("HOME", home.as_str())?;
        env::set_var("XDG_CONFIG_HOME", config.as_str())?;
    }
    let h = home.as_path();
    println("{} {} {} {}", shown(env::download_dir(), h), shown(env::audio_dir(), h), shown(env::desktop_dir(), h), shown(env::video_dir(), h));
    fs::remove_dir_all(home.as_path())?;
    Ok(())
}
"#);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let expected = if cfg!(target_os = "macos") {
        "Downloads Music Desktop Movies\n"
    } else {
        "Incoming /srv/music - -\n"
    };
    assert_eq!(out.stdout, expected);
}
