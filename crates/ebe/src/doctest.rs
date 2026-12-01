//! `ebe test --doc`: the examples in doc comments, built and run as tests.
//!
//! Each fenced code block in a `///` or `//!` comment of the project that holds Ebe (no
//! language, or `ebe`) becomes a test in a copy of the project under `.ebe/doctest`: a file
//! `__doc_<file>_<line>_test.ebe` next to the documented file, so the example sees what its
//! package sees. The block's statements are the test's body; a block with a `fn main` keeps
//! its items and the test calls `main`. An `ignore` example is left out, a `no_run` one is
//! only built, a `should_panic` one has to panic, and a line starting with `# ` is built but
//! not shown in the documentation. Errors in an example are reported where it is
//! written.

use std::path::{Path, PathBuf};

/// One example: where it is, its lines, and what its fence says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    /// The documented file, from the project's root: `src/geo/geo.ebe`.
    pub rel: String,
    /// The line of the opening fence, from 1.
    pub line: usize,
    /// Each line of code: its line in the file (from 1), the byte column the code starts at
    /// there, and the code.
    pub code: Vec<(usize, usize, String)>,
    pub ignore: bool,
    pub no_run: bool,
    pub should_panic: bool,
}

/// The examples in the doc comments of a file's text.
pub fn extract(rel: &str, text: &str) -> Vec<Example> {
    let mut out = Vec::new();
    let mut open: Option<Example> = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let indent = line.len() - line.trim_start().len();
        let rest = &line[indent..];
        let doc = ((rest.starts_with("///") && !rest.starts_with("////")) || rest.starts_with("//!")).then_some(3);
        let Some(marker) = doc else {
            // a block that the comment does not close is not an example
            open = None;
            continue;
        };
        let mut start = indent + marker;
        if line[start..].starts_with(' ') {
            start += 1;
        }
        let content = &line[start..];
        let fence = content.trim_start().strip_prefix("```");
        match (&mut open, fence) {
            (None, Some(info)) => {
                let words: Vec<&str> = info.split([',', ' ']).map(str::trim).filter(|w| !w.is_empty()).collect();
                let known = ["ebe", "ignore", "no_run", "should_panic"];
                if words.iter().all(|w| known.contains(w)) {
                    open = Some(Example {
                        rel: rel.to_string(),
                        line: number,
                        code: Vec::new(),
                        ignore: words.contains(&"ignore"),
                        no_run: words.contains(&"no_run"),
                        should_panic: words.contains(&"should_panic"),
                    });
                } else {
                    // another language: skip to its closing fence
                    open = Some(Example { rel: String::new(), line: 0, code: Vec::new(), ignore: true, no_run: true, should_panic: false });
                }
            }
            (Some(_), Some(_)) => {
                let example = open.take().unwrap();
                if !example.rel.is_empty() && !example.code.iter().all(|(_, _, c)| c.trim().is_empty()) {
                    out.push(example);
                }
            }
            (Some(example), None) => {
                // `# ` hides a line from the documentation, not from the example
                let trimmed = content.trim_start();
                let lead = content.len() - trimmed.len();
                let (code, shift) = if trimmed == "#" {
                    (String::new(), 0)
                } else if let Some(hidden) = trimmed.strip_prefix("# ") {
                    (format!("{}{hidden}", &content[..lead]), 2)
                } else {
                    (content.to_string(), 0)
                };
                example.code.push((number, start + shift, code));
            }
            (None, None) => {}
        }
    }
    out
}

/// The `_test.ebe`-free `.ebe` files under `dir`, from `root`.
fn sources(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "ebe")
            && !path.to_string_lossy().ends_with("_test.ebe")
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Every example of the project's sources.
pub fn examples(root: &Path) -> Vec<Example> {
    let mut files = Vec::new();
    sources(root, &root.join("src"), &mut files);
    files.sort();
    let mut out = Vec::new();
    for rel in files {
        if let Ok(text) = std::fs::read_to_string(root.join(&rel)) {
            out.extend(extract(&rel, &text));
        }
    }
    out
}

/// Where a line of a generated file came from.
#[derive(Debug, Clone)]
pub struct Origin {
    pub rel: String,
    pub line: usize,
    /// How many bytes further right the code is in the original line than in the generated.
    pub shift: isize,
}

/// The generated files, from the doctest project's root, each with the origin of its lines
/// (by line, from 1; `None` for what was added around the example).
pub type Mapping = Vec<(String, Vec<Option<Origin>>)>;

/// The name of an example's test: `doc_geo_line_12`.
pub fn test_function(example: &Example) -> String {
    let stem = Path::new(&example.rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("doc_{clean}_line_{}", example.line)
}

/// The test file of an example, and where each of its lines came from.
fn generate(example: &Example) -> (String, Vec<Option<Origin>>) {
    let mut text = String::new();
    let mut origins: Vec<Option<Origin>> = Vec::new();
    let mut add = |line: String, origin: Option<Origin>, text: &mut String| {
        text.push_str(&line);
        text.push('\n');
        origins.push(origin);
    };
    let origin = |l: usize, column: usize, indent: usize| Origin { rel: example.rel.clone(), line: l, shift: column as isize - indent as isize };
    let has_main = example.code.iter().any(|(_, _, c)| c.trim_start().starts_with("fn main("));
    // `use` lines go before the test
    for (l, column, code) in example.code.iter().filter(|(_, _, c)| c.trim_start().starts_with("use ")) {
        add(code.clone(), Some(origin(*l, *column, 0)), &mut text);
    }
    let body: Vec<&(usize, usize, String)> = example.code.iter().filter(|(_, _, c)| !c.trim_start().starts_with("use ")).collect();
    if has_main {
        for (l, column, code) in &body {
            add(code.clone(), Some(origin(*l, *column, 0)), &mut text);
        }
    }
    // `should_panic` is set on the test the build reports, as any panic will do
    let attr = "#[test]".to_string();
    let name = test_function(example);
    if example.no_run && !has_main {
        // built, never run
        add(format!("fn {name}_body() {{"), None, &mut text);
        for (l, column, code) in &body {
            add(format!("    {code}"), Some(origin(*l, *column, 4)), &mut text);
        }
        add("}".to_string(), None, &mut text);
    }
    add(attr, None, &mut text);
    add(format!("fn {name}() {{"), None, &mut text);
    if !example.no_run {
        if has_main {
            add("    main();".to_string(), None, &mut text);
        } else {
            for (l, column, code) in &body {
                add(format!("    {code}"), Some(origin(*l, *column, 4)), &mut text);
            }
        }
    }
    add("}".to_string(), None, &mut text);
    (text, origins)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?.flatten() {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_tree(&path, &target)?;
        } else if !path.to_string_lossy().ends_with("_test.ebe") {
            std::fs::copy(&path, &target).map_err(|e| format!("cannot copy {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Make the doctest project for `examples` under `.ebe/doctest`: a copy of the project
/// without its tests, with the examples as tests.
pub fn prepare(root: &Path, examples: &[Example]) -> Result<(PathBuf, Mapping), String> {
    let dir = root.join(".ebe").join("doctest");
    // only the sources: the build state of an earlier run stays
    let _ = std::fs::remove_dir_all(dir.join("src"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // the manifest, with its path dependencies made absolute
    let text = std::fs::read_to_string(root.join("ebe.toml")).map_err(|e| format!("cannot read ebe.toml: {e}"))?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("invalid ebe.toml: {e}"))?;
    if let Some(deps) = doc.get_mut("dependencies").and_then(|d| d.as_table_like_mut()) {
        for (_, dep) in deps.iter_mut() {
            if let Some(table) = dep.as_table_like_mut()
                && let Some(path) = table.get("path").and_then(|p| p.as_str()).map(str::to_string)
            {
                let absolute = root.join(&path);
                table.insert("path", toml_edit::value(absolute.to_string_lossy().replace('\\', "/")));
            }
        }
    }
    rewrite_relative_paths(&mut doc, root);
    std::fs::write(dir.join("ebe.toml"), doc.to_string()).map_err(|e| e.to_string())?;
    let lock = root.join(ebe_engine::deps::LOCKFILE);
    if lock.is_file() {
        std::fs::copy(&lock, dir.join(ebe_engine::deps::LOCKFILE)).map_err(|e| e.to_string())?;
    }
    copy_tree(&root.join("src"), &dir.join("src"))?;
    let mut mapping = Vec::new();
    // an `ignore` example is not even built
    for example in examples.iter().filter(|e| !e.ignore) {
        let (text, origins) = generate(example);
        let parent = Path::new(&example.rel).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        let rel = format!("{parent}/__{}_test.ebe", test_function(example));
        std::fs::write(dir.join(&rel), text).map_err(|e| format!("cannot write {rel}: {e}"))?;
        mapping.push((rel, origins));
    }
    Ok((dir, mapping))
}

/// Make relative paths in `[native]` and `[metadata]` tables absolute against `root`, so
/// staged doctests under `.ebe/doctest/` find the project's native sources and assets.
fn rewrite_relative_paths(doc: &mut toml_edit::DocumentMut, root: &Path) {
    let abs = |p: &str| {
        let path = Path::new(p);
        let full = if path.is_absolute() { path.to_path_buf() } else { root.join(path) };
        full.to_string_lossy().replace('\\', "/")
    };
    fn rewrite_array(table: &mut dyn toml_edit::TableLike, key: &str, abs: &dyn Fn(&str) -> String) {
        if let Some(arr) = table.get_mut(key).and_then(|v| v.as_array_mut()) {
            for item in arr.iter_mut() {
                if let Some(s) = item.as_str().map(str::to_string) {
                    *item = toml_edit::Value::from(abs(&s));
                }
            }
        }
    }
    fn rewrite_native(table: &mut dyn toml_edit::TableLike, abs: &dyn Fn(&str) -> String) {
        for key in ["sources", "include", "pkg_config_path"] {
            rewrite_array(table, key, abs);
        }
        for sub in ["desktop", "macos", "linux", "windows", "emscripten"] {
            if let Some(t) = table.get_mut(sub).and_then(|v| v.as_table_like_mut()) {
                for key in ["sources", "include", "pkg_config_path"] {
                    rewrite_array(t, key, abs);
                }
            }
        }
    }
    fn rewrite_meta(table: &mut dyn toml_edit::TableLike, abs: &dyn Fn(&str) -> String) {
        if let Some(icon) = table.get("icon").and_then(|v| v.as_str()).map(str::to_string) {
            table.insert("icon", toml_edit::value(abs(&icon)));
        }
        if let Some(res) = table.get_mut("resources").and_then(|v| v.as_array_mut()) {
            for item in res.iter_mut() {
                if let Some(s) = item.as_str().map(str::to_string) {
                    *item = toml_edit::Value::from(abs(&s));
                } else if let Some(inline) = item.as_inline_table_mut()
                    && let Some(src) = inline.get("src").and_then(|v| v.as_str()).map(str::to_string)
                {
                    inline.insert("src", toml_edit::Value::from(abs(&src)));
                }
            }
        }
        for sub in ["desktop", "macos", "linux", "windows", "emscripten"] {
            if let Some(t) = table.get_mut(sub).and_then(|v| v.as_table_like_mut())
                && let Some(icon) = t.get("icon").and_then(|v| v.as_str()).map(str::to_string)
            {
                t.insert("icon", toml_edit::value(abs(&icon)));
            }
        }
    }
    if let Some(native) = doc.get_mut("native").and_then(|v| v.as_table_like_mut()) {
        rewrite_native(native, &abs);
    }
    if let Some(meta) = doc.get_mut("metadata").and_then(|v| v.as_table_like_mut()) {
        rewrite_meta(meta, &abs);
    }
    if let Some(bins) = doc.get_mut("bin").and_then(|v| v.as_array_of_tables_mut()) {
        for bin in bins.iter_mut() {
            if let Some(meta) = bin.get_mut("metadata").and_then(|v| v.as_table_like_mut()) {
                rewrite_meta(meta, &abs);
            }
        }
    }
}

/// Line (from 1) and byte column of an offset.
fn line_col(text: &str, offset: u32) -> (usize, usize) {
    let at = (offset as usize).min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (text[..at].matches('\n').count() + 1, at - start)
}

/// The offset of a line and column.
fn offset_of(text: &str, line: usize, column: usize) -> u32 {
    let start: usize = text.split_inclusive('\n').take(line.saturating_sub(1)).map(str::len).sum();
    (start + column).min(text.len()) as u32
}

/// A diagnostic of the doctest project as one of the project: in a generated file, at the
/// line of the example it came from, or `None` for what was generated around an example; in
/// a copied file, at the same place in the original. Warnings in examples are dropped.
pub fn map_back(
    root: &Path,
    dir: &Path,
    mapping: &Mapping,
    d: ebe_daemon::proto::WireDiagnostic,
) -> Option<ebe_daemon::proto::WireDiagnostic> {
    let rel = d.path.strip_prefix(dir).ok()?.to_string_lossy().replace('\\', "/");
    let Some((_, origins)) = mapping.iter().find(|(r, _)| *r == rel) else {
        return Some(ebe_daemon::proto::WireDiagnostic { path: root.join(&rel), ..d });
    };
    if !d.error {
        return None;
    }
    let generated = std::fs::read_to_string(&d.path).ok()?;
    let place = |span: (u32, u32)| -> Option<(String, (u32, u32))> {
        let (line, col) = line_col(&generated, span.0);
        let (end_line, end_col) = line_col(&generated, span.1);
        let origin = origins.get(line - 1)?.as_ref()?;
        let original = std::fs::read_to_string(root.join(&origin.rel)).ok()?;
        let column = (col as isize + origin.shift).max(0) as usize;
        let start = offset_of(&original, origin.line, column);
        let end = if end_line == line { start + (end_col - col) as u32 } else { offset_of(&original, origin.line + 1, 0).saturating_sub(1) };
        Some((origin.rel.clone(), (start, end.max(start))))
    };
    let (file, span) = match place(d.span) {
        Some(found) => found,
        // what was added around an example: point at its fence
        None => {
            let example = origins.iter().flatten().next()?;
            let original = std::fs::read_to_string(root.join(&example.rel)).ok()?;
            let at = offset_of(&original, example.line.saturating_sub(1).max(1), 0);
            (example.rel.clone(), (at, at))
        }
    };
    let notes = d.notes.into_iter().filter_map(|(span, message)| place(span).map(|(_, span)| (span, message))).collect();
    Some(ebe_daemon::proto::WireDiagnostic { path: root.join(file), span, notes, ..d })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_come_from_fenced_ebe_blocks_of_doc_comments() {
        let text = "/// Adds.\n///\n/// ```\n/// let x = add(1, 2);\n/// # let hidden = 3;\n/// assert_eq(x, 3);\n/// ```\n///\n/// ```text\n/// not code\n/// ```\n///\n/// ```should_panic\n/// add_or_panic();\n/// ```\npub fn add(a: i32, b: i32) -> i32 { a + b }\n\n// ```\n// not a doc comment\n// ```\n";
        let found = extract("src/math.ebe", text);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(found[0].line, 3);
        let code: Vec<&str> = found[0].code.iter().map(|(_, _, c)| c.as_str()).collect();
        assert_eq!(code, ["let x = add(1, 2);", "let hidden = 3;", "assert_eq(x, 3);"]);
        assert_eq!((found[0].code[0].0, found[0].code[0].1), (4, 4));
        assert_eq!(found[0].code[1].1, 6);
        assert!(found[1].should_panic && !found[1].ignore);
        assert_eq!(test_function(&found[0]), "doc_math_line_3");
    }

    #[test]
    fn a_test_wraps_statements_and_calls_main() {
        let example = Example {
            rel: "src/a.ebe".into(),
            line: 1,
            code: vec![(2, 4, "use core::Cell;".into()), (3, 4, "let c = Cell::new(1);".into())],
            ignore: false,
            no_run: false,
            should_panic: false,
        };
        let (text, origins) = generate(&example);
        assert_eq!(text, "use core::Cell;\n#[test]\nfn doc_a_line_1() {\n    let c = Cell::new(1);\n}\n");
        assert_eq!(origins[3].as_ref().map(|o| (o.line, o.shift)), Some((3, 0)));
        let with_main = Example { code: vec![(2, 4, "fn main() {}".into())], no_run: true, ..example };
        let (text, _) = generate(&with_main);
        assert_eq!(text, "fn main() {}\n#[test]\nfn doc_a_line_1() {\n}\n");
    }
}
