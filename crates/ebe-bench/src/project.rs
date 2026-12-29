//! A benchmark project: the same program as an Ebe port and a Rust port, with
//! marked places where the runner edits the source between builds.

use std::path::{Path, PathBuf};

use crate::tool::Lang;

/// Ends the line whose last number the runner changes to edit a function body.
pub const BODY_MARK: &str = "// bench:body";
/// Stands alone on the line after which the runner adds a public function.
pub const API_MARK: &str = "// bench:api";
/// Marks the return type of a function called by other packages.
pub const USED_API_MARK: &str = "// bench:used-api";

fn with_used_api(text: &str, length: u64) -> Option<String> {
    let marker = text.find(USED_API_MARK)?;
    let start = text[..marker].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..marker];
    if !line.starts_with("pub fn bench_used()") {
        return None;
    }
    Some(format!(
        "{}pub fn bench_used() -> [i64; {length}] {{ [0; {length}] }} {}",
        &text[..start],
        &text[marker..],
    ))
}

/// `text` with the number on the body-marker line replaced by `n`.
pub fn with_body(text: &str, n: u64) -> Option<String> {
    let at = text.find(BODY_MARK)?;
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let code = &text[line_start..at];
    let end = code.rfind(|c: char| c.is_ascii_digit())? + 1;
    let start = code[..end].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    Some(format!("{}{}{n}{}", &text[..line_start], &code[..start], &text[line_start + end..]))
}

/// `text` with the public function after the API marker replaced by one named after `n`.
pub fn with_api(text: &str, n: u64) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 64);
    let mut lines = text.split_inclusive('\n').peekable();
    let mut found = false;
    while let Some(line) = lines.next() {
        out.push_str(line);
        if !found && line.trim() == API_MARK {
            found = true;
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("pub fn bench_api_{n}() -> i64 {{ {n} }}\n"));
            if lines.peek().is_some_and(|next| next.starts_with("pub fn bench_api_")) {
                lines.next();
            }
        }
    }
    found.then_some(out)
}

struct Marked {
    path: PathBuf,
    original: String,
}

/// One language's port of a project, copied to a place where it can be built and edited.
pub struct Side {
    pub dir: PathBuf,
    pub lines: usize,
    pub files: usize,
    body: Marked,
    api: Marked,
    used_api: Option<Marked>,
}

impl Side {
    /// Read the port in `dir`, count its source, and find its edit markers.
    pub fn scan(dir: &Path, lang: Lang) -> Result<Side, String> {
        let mut sources = Vec::new();
        collect_sources(dir, lang.extension(), &mut sources)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        sources.sort();
        let mut lines = 0;
        let mut body = None;
        let mut api = None;
        let mut used_api = None;
        for path in &sources {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            lines += text.lines().filter(|line| !line.trim().is_empty()).count();
            for (mark, slot) in
                [(BODY_MARK, &mut body), (API_MARK, &mut api), (USED_API_MARK, &mut used_api)]
            {
                if text.contains(mark) {
                    if slot.is_some() {
                        return Err(format!("{} has more than one `{mark}` marker", dir.display()));
                    }
                    *slot = Some(Marked { path: path.clone(), original: text.clone() });
                }
            }
        }
        let body = body.ok_or_else(|| format!("{} has no `{BODY_MARK}` marker", dir.display()))?;
        let api = api.ok_or_else(|| format!("{} has no `{API_MARK}` marker", dir.display()))?;
        if with_body(&body.original, 1).is_none() {
            return Err(format!("{}: no number before `{BODY_MARK}`", body.path.display()));
        }
        if with_api(&api.original, 1).is_none() {
            return Err(format!(
                "{}: `{API_MARK}` must stand on a line of its own",
                api.path.display()
            ));
        }
        if let Some(mark) = &used_api
            && with_used_api(&mark.original, 1).is_none()
        {
            return Err(format!(
                "{}: expected the called benchmark function before `{USED_API_MARK}`",
                mark.path.display()
            ));
        }
        Ok(Side { dir: dir.to_path_buf(), lines, files: sources.len(), body, api, used_api })
    }

    /// Restore the original contents of the marked files.
    pub fn restore(&self) -> Result<(), String> {
        write(&self.body.path, &self.body.original)?;
        write(&self.api.path, &self.api.original)?;
        if let Some(mark) = &self.used_api
            && mark.path != self.api.path
            && mark.path != self.body.path
        {
            write(&mark.path, &mark.original)?;
        }
        Ok(())
    }

    pub fn has_used_api(&self) -> bool {
        self.used_api.is_some()
    }

    pub fn edit_used_api(&self, length: u64) -> Result<(), String> {
        let mark = self.used_api.as_ref().ok_or("no called public function is marked")?;
        let current = read(&mark.path)?;
        write(&mark.path, &with_used_api(&current, length).expect("marker checked by scan"))
    }

    /// Change one function body; a different `n` gives a different program.
    pub fn edit_body(&self, n: u64) -> Result<(), String> {
        let current = read(&self.body.path)?;
        write(&self.body.path, &with_body(&current, n).expect("marker checked by scan"))
    }

    /// Change what a package offers to others by adding a public function.
    pub fn edit_api(&self, n: u64) -> Result<(), String> {
        let current = read(&self.api.path)?;
        write(&self.api.path, &with_api(&current, n).expect("marker checked by scan"))
    }
}

/// The same program in both languages.
pub struct Project {
    pub name: String,
    pub generated: bool,
    /// What the program prints. Known in advance for the projects in the repository; for a
    /// generated one it is what the first successful build printed.
    pub expected: Option<String>,
    pub ebe: Side,
    pub rust: Side,
}

impl Project {
    /// Read a project whose ports are in `root/ebe` and `root/rust`.
    pub fn open(name: &str, root: &Path, generated: bool) -> Result<Project, String> {
        // Git may check the file out with CRLF line endings on Windows
        let expected = std::fs::read_to_string(root.join("expected.txt"))
            .ok()
            .map(|text| text.replace("\r\n", "\n"));
        Ok(Project {
            name: name.to_string(),
            generated,
            expected,
            ebe: Side::scan(&root.join(Lang::Ebe.dir()), Lang::Ebe)?,
            rust: Side::scan(&root.join(Lang::Rust.dir()), Lang::Rust)?,
        })
    }

    pub fn side(&self, lang: Lang) -> &Side {
        match lang {
            Lang::Ebe => &self.ebe,
            Lang::Rust => &self.rust,
        }
    }
}

/// Names of the projects kept in `dir`, one sub-directory each.
pub fn list(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.path().join(Lang::Ebe.dir()).is_dir() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Copy a project without anything a build left in it.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if name == ".ebe" || name == "target" {
            continue;
        }
        let (source, dest) = (entry.path(), to.join(&name));
        if source.is_dir() {
            copy_tree(&source, &dest)?;
        } else {
            std::fs::copy(&source, &dest).map_err(|e| format!("{}: {e}", source.display()))?;
        }
    }
    Ok(())
}

fn collect_sources(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != ".ebe" && name != "target" {
                collect_sources(&path, extension, out)?;
            }
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_edit_changes_the_last_number_before_the_marker() {
        let text = "fn f() -> i64 {\n    10 + 0 // bench:body\n}\n";
        assert_eq!(with_body(text, 42).unwrap(), "fn f() -> i64 {\n    10 + 42 // bench:body\n}\n");
        let again = with_body(&with_body(text, 42).unwrap(), 7).unwrap();
        assert_eq!(again, "fn f() -> i64 {\n    10 + 7 // bench:body\n}\n");
        assert_eq!(with_body("let x = y; // bench:body\n", 1), None);
        assert_eq!(with_body("no marker\n", 1), None);
    }

    #[test]
    fn the_api_edit_keeps_one_generated_function() {
        let text = "// bench:api\n\nfn main() {}\n";
        let once = with_api(text, 1).unwrap();
        assert_eq!(once, "// bench:api\npub fn bench_api_1() -> i64 { 1 }\n\nfn main() {}\n");
        let twice = with_api(&once, 2).unwrap();
        assert_eq!(twice, "// bench:api\npub fn bench_api_2() -> i64 { 2 }\n\nfn main() {}\n");
        assert_eq!(with_api("fn main() {} // bench:api\n", 1), None);
    }
}
