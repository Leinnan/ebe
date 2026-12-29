//! The Agent Skill in `skills/ebe/SKILL.md` teaches coding agents to write Ebe. What it shows
//! has to be true: its complete programs check and are formatted, and its tests pass.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

fn skill() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills/ebe/SKILL.md");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The code blocks marked `ebe`.
fn ebe_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        match (&mut current, line.trim_end()) {
            (None, "```ebe") => current = Some(String::new()),
            (Some(_), "```") => blocks.extend(current.take()),
            (Some(block), line) => {
                block.push_str(line);
                block.push('\n');
            }
            (None, _) => {}
        }
    }
    blocks
}

fn ebe(dir: &Path, args: &[&str]) -> Output {
    Command::new(EBE)
        .args(args)
        .current_dir(dir)
        .env("EBE_DAEMON_IDLE_SECS", "60")
        .output()
        .unwrap()
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[test]
fn the_skill_says_what_it_is_for() {
    let skill = skill();
    let lines: Vec<_> = skill.lines().collect();
    let mut sections = lines.split(|line| *line == "---");
    let before = sections.next().unwrap();
    let front = sections.next().unwrap_or_default();
    assert!(
        before.is_empty() && sections.next().is_some(),
        "SKILL.md starts with front matter between `---` lines"
    );
    assert!(front.contains(&"name: ebe"), "{front:?}");
    let description =
        front.iter().find_map(|l| l.strip_prefix("description: ")).expect("a description");
    assert!(description.contains("not Rust") && description.len() < 1024, "{description}");
}

#[test]
fn the_skills_examples_work() {
    let base = std::env::temp_dir().join(format!("ebe-skill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let blocks = ebe_blocks(&skill());
    let programs: Vec<&String> = blocks.iter().filter(|b| b.contains("fn main(")).collect();
    let tests: Vec<&String> = blocks.iter().filter(|b| b.contains("#[test]")).collect();
    assert!(!programs.is_empty() && !tests.is_empty(), "the skill shows a program and a test");

    for (i, program) in programs.iter().enumerate() {
        let name = format!("program{i}");
        assert!(ebe(&base, &["new", &name]).status.success());
        let dir = base.join(&name);
        std::fs::write(dir.join("src/main.ebe"), program).unwrap();
        let out = ebe(&dir, &["check"]);
        assert!(
            out.status.success(),
            "a program of the skill does not check:\n{program}\n{}",
            text(&out)
        );
        let out = ebe(&dir, &["fmt", "--check"]);
        assert!(
            out.status.success(),
            "a program of the skill is not formatted:\n{program}\n{}",
            text(&out)
        );
        let _ = ebe(&dir, &["daemon", "stop"]);
    }

    // the tests are about the function a new library starts with
    assert!(ebe(&base, &["new", "greeter", "--lib"]).status.success());
    let dir = base.join("greeter");
    std::fs::write(
        dir.join("src/greeter_test.ebe"),
        tests.iter().map(|t| t.as_str()).collect::<Vec<_>>().join("\n"),
    )
    .unwrap();
    let out = ebe(&dir, &["test"]);
    let _ = ebe(&dir, &["daemon", "stop"]);
    assert!(out.status.success(), "the skill's tests fail:\n{}", text(&out));

    let _ = std::fs::remove_dir_all(&base);
}
