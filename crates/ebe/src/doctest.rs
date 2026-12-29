//! `ebe test --doc`: the examples in doc comments, built and run as tests.
//!
//! Each fenced code block in a `///` or `//!` comment of the project that holds Ebe (no
//! language, or `ebe`) becomes a test in a copy of the project under `.ebe/doctest`: a file
//! beside the documented source, so the example sees what its
//! package sees. The block's statements are the test's body; a block with a `fn main` keeps
//! its items and the test calls `main`. An `ignore` example is left out, a `no_run` one is
//! only built, a `should_panic` one has to panic, and a line starting with `# ` is built but
//! not shown in the documentation. Errors in an example are reported where it is
//! written.

use std::path::{Path, PathBuf};

pub use ebe_doc_model::examples::{Example, extract, test_function};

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

/// The core library's examples, ready to build: a pristine copy of the library under
/// `.ebe/core-doctest/pristine/core` to read them from and point errors at, and the copy the
/// tests are built in, `.ebe/core-doctest/core`, with the examples' test files. Gives the
/// examples, the directory the original files are under (as `core/...`), the directory the
/// generated ones are under, and where each generated line came from.
pub fn prepare_core(root: &Path) -> Result<(Vec<Example>, PathBuf, PathBuf, Mapping), String> {
    let dir = root.join(".ebe").join("core-doctest");
    let pristine = dir.join("pristine");
    // the copy is the library of the compiler that runs now: another compiler may have
    // written it, and its marker would keep it as it was
    let _ = ebe_cache::shared::remove_file(
        &pristine.join("core").join(ebe_cache::shared::CORE_VERIFIED),
    );
    ebe_engine::materialise_core(&pristine.join("core"))?;
    let mut files = Vec::new();
    sources(&pristine, &pristine.join("core"), &mut files);
    files.sort();
    let mut examples = Vec::new();
    for rel in files {
        if let Ok(text) = std::fs::read_to_string(pristine.join(&rel)) {
            examples.extend(extract(&rel, &text));
        }
    }
    let copy = ebe_engine::core_doctest_sources(root);
    // the library's files are read-only, and so are their copies
    let _ = ebe_cache::shared::remove_tree(&copy);
    copy_tree(&pristine.join("core"), &copy)?;
    let _ = ebe_cache::shared::remove_file(&copy.join(ebe_cache::shared::CORE_VERIFIED));
    // Each core example gets its own package because it imports the library as a user would.
    let mut mapping = Vec::new();
    for example in examples.iter().filter(|e| !e.ignore) {
        let key = test_file_key(example);
        let folder = format!("core/doctest_{key}");
        std::fs::create_dir_all(dir.join(&folder))
            .map_err(|e| format!("cannot create {folder}: {e}"))?;
        mapping.push(write_test(&dir, &folder, example, &[])?);
    }
    Ok((examples, pristine, dir, mapping))
}

/// Writes each example's test file next to the file it is written in, under `dir`.
fn write_tests(dir: &Path, examples: &[Example], packages: &[String]) -> Result<Mapping, String> {
    let mut mapping = Vec::new();
    // an `ignore` example is not even built
    for example in examples.iter().filter(|e| !e.ignore) {
        let parent = Path::new(&example.rel)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        mapping.push(write_test(dir, &parent, example, packages)?);
    }
    Ok(mapping)
}

/// Writes an example's test file in `folder` (from `dir`), and says where its lines came from.
fn write_test(
    dir: &Path,
    folder: &str,
    example: &Example,
    packages: &[String],
) -> Result<(String, Vec<Option<Origin>>), String> {
    let (text, origins) = generate(example, packages);
    let rel = format!("{folder}/__doc_{}_test.ebe", test_file_key(example));
    std::fs::write(dir.join(&rel), text).map_err(|e| format!("cannot write {rel}: {e}"))?;
    Ok((rel, origins))
}

/// Keep staged paths short even when a test's full source-relative name is long.
fn test_file_key(example: &Example) -> String {
    ebe_cache::hex(&ebe_cache::hash(test_function(example).as_bytes()))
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

/// The test file of an example, and where each of its lines came from.
fn generate(example: &Example, packages: &[String]) -> (String, Vec<Option<Origin>>) {
    let mut text = String::new();
    let mut origins: Vec<Option<Origin>> = Vec::new();
    let mut add = |line: String, origin: Option<Origin>, text: &mut String| {
        text.push_str(&line);
        text.push('\n');
        origins.push(origin);
    };
    let origin = |l: usize, column: usize, indent: usize| Origin {
        rel: example.rel.clone(),
        line: l,
        shift: column as isize - indent as isize,
    };
    let has_main = example.code.iter().any(|(_, _, c)| c.trim_start().starts_with("fn main("));
    // the package and its dependencies need no `use` to be named, as in the package's users'
    // code they would: `raylib::init_window(..)`
    let lines: Vec<&str> = example.code.iter().map(|(_, _, c)| c.as_str()).collect();
    for name in unimported(&lines, packages) {
        add(format!("use {name};"), None, &mut text);
    }
    // `use` lines go before the test
    for (l, column, code) in
        example.code.iter().filter(|(_, _, c)| c.trim_start().starts_with("use "))
    {
        add(code.clone(), Some(origin(*l, *column, 0)), &mut text);
    }
    let rest: Vec<(usize, usize, String)> = example
        .code
        .iter()
        .filter(|(_, _, c)| !c.trim_start().starts_with("use "))
        .cloned()
        .collect();
    // items go before the test too, since a function holds statements only; with a `main`
    // everything is an item
    let (items, mut body) = if has_main { (rest, Vec::new()) } else { split_items(rest) };
    for (l, column, code) in &items {
        add(code.clone(), Some(origin(*l, *column, 0)), &mut text);
    }
    // a failure that `?` would return fails the test instead, whatever its type
    unwrap_questions(&mut body);
    // `value // => shown` checks what the value shows as
    let body = expect_values(body, &example.rel);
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
            // a `main` that takes the program's arguments is given none
            let takes_args = example.code.iter().any(|(_, _, c)| {
                c.trim_start()
                    .strip_prefix("fn main(")
                    .is_some_and(|rest| !rest.trim_start().starts_with(')'))
            });
            add(
                if takes_args { "    main(Vec::new());" } else { "    main();" }.to_string(),
                None,
                &mut text,
            );
        } else {
            for (l, column, code) in &body {
                add(format!("    {code}"), Some(origin(*l, *column, 4)), &mut text);
            }
        }
    }
    add("}".to_string(), None, &mut text);
    (text, origins)
}

/// The lines of an example that declare items (`struct`, `enum`, `impl`, `fn` and the rest,
/// with their attributes and doc comments), and its statements.
type Lines = Vec<(usize, usize, String)>;
fn split_items(lines: Lines) -> (Lines, Lines) {
    use ebe_syntax::SyntaxKind::{L_BRACE, R_BRACE};
    const STARTS: [&str; 12] = [
        "struct ", "enum ", "impl ", "impl<", "trait ", "fn ", "const ", "static ", "type ",
        "pub ", "extern ", "#[",
    ];
    let mut items = Vec::new();
    let mut statements = Vec::new();
    // inside an item: how deep in braces, and whether a brace has opened yet
    let mut item: Option<(i64, bool)> = None;
    for line in lines {
        let code = line.2.trim_start();
        if item.is_none() && STARTS.iter().any(|s| code.starts_with(s)) {
            item = Some((0, false));
        }
        let Some((depth, opened)) = &mut item else {
            statements.push(line);
            continue;
        };
        for token in ebe_syntax::lex(&line.2) {
            match token.kind {
                L_BRACE => {
                    *depth += 1;
                    *opened = true;
                }
                R_BRACE => *depth -= 1,
                _ => {}
            }
        }
        let attribute_or_doc = code.starts_with("#[") || code.starts_with("///") || code.is_empty();
        // an item ends where its braces close, or at its `;` (`struct Unit;`, `const N: i32 = 1;`)
        let ended = *depth <= 0 && (*opened || code.ends_with(';')) && !attribute_or_doc;
        items.push(line);
        if ended {
            item = None;
        }
    }
    (items, statements)
}

/// Of `packages`, those the example names as `name::…` without a `use name;` of its own.
fn unimported(code: &[&str], packages: &[String]) -> Vec<String> {
    use ebe_syntax::SyntaxKind::{COLON2, COMMENT, IDENT, WHITESPACE};
    let text: String = code
        .iter()
        .filter(|l| !l.trim_start().starts_with("use "))
        .map(|l| format!("{l}\n"))
        .collect();
    let mut tokens = Vec::new();
    let mut at = 0usize;
    for token in ebe_syntax::lex(&text) {
        let end = at + token.len as usize;
        if !matches!(token.kind, WHITESPACE | COMMENT) {
            tokens.push((token.kind, &text[at..end]));
        }
        at = end;
    }
    let mut named: Vec<String> = Vec::new();
    for (i, (kind, word)) in tokens.iter().enumerate() {
        let first = i == 0 || tokens[i - 1].0 != COLON2;
        if *kind == IDENT
            && first
            && tokens.get(i + 1).is_some_and(|t| t.0 == COLON2)
            && packages.iter().any(|p| p == word)
            && !named.iter().any(|n| n == word)
        {
            named.push(word.to_string());
        }
    }
    named.retain(|name| !code.iter().any(|l| l.trim() == format!("use {name};")));
    named
}

/// Turns each statement that ends in `// => text` into the statement and a check that its
/// value (or, for `let name = …;`, the name's) shows as `text` with `{:?}`.
fn expect_values(body: Lines, rel: &str) -> Lines {
    use ebe_syntax::SyntaxKind::COMMENT;
    let mut out = Vec::with_capacity(body.len());
    for (line, column, code) in body {
        let mut at = 0usize;
        let mut arrow = None;
        for token in ebe_syntax::lex(&code) {
            let end = at + token.len as usize;
            if token.kind == COMMENT && code[at..end].starts_with("// =>") {
                arrow = Some(at);
            }
            at = end;
        }
        let Some(arrow) = arrow else {
            out.push((line, column, code));
            continue;
        };
        let expected = code[arrow + "// =>".len()..].trim().to_string();
        let statement = code[..arrow].trim_end();
        let indent = &statement[..statement.len() - statement.trim_start().len()];
        let statement = statement.trim_start();
        if statement.is_empty() {
            out.push((line, column, code));
            continue;
        }
        let value = statement.strip_suffix(';').unwrap_or(statement).trim_end();
        let literal = expected.replace('\\', "\\\\").replace('"', "\\\"");
        let place = format!("{rel}:{line}");
        let check = |what: &str| {
            format!(
                "{indent}assert_eq(format(\"{{:?}}\", {what}), \"{literal}\", \"the value at {place}\");"
            )
        };
        if let Some(binding) = value.strip_prefix("let ") {
            // `let n = s.len(); // => 3` checks `n`
            let name = binding.trim_start().strip_prefix("mut ").unwrap_or(binding.trim_start());
            let name: String =
                name.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            out.push((line, column, format!("{indent}{value};")));
            if name.is_empty() || name == "_" {
                out.push((line, column, format!("{indent}panic(\"`// =>` at {place} follows a `let` that names no one value\");")));
            } else {
                out.push((line, column, check(&name)));
            }
        } else {
            // the expression itself stays where it was written, so errors in it are found there
            out.push((line, column, check(&format!("({value})"))));
        }
    }
    out
}

/// Turns each `?` of the example's own statements (not those in its closures and functions,
/// which return what they say) into `.unwrap()`: a test returns nothing, and an error has no
/// one type to be returned as.
fn unwrap_questions(body: &mut [(usize, usize, String)]) {
    use ebe_syntax::SyntaxKind::{CLOSURE_EXPR, FN, QUESTION, SOURCE_FILE, TRY_EXPR};
    if !body.iter().any(|(_, _, c)| c.contains('?')) {
        return;
    }
    let mut source = String::from("fn __example() {\n");
    let mut starts = Vec::with_capacity(body.len());
    for (_, _, code) in body.iter() {
        starts.push(source.len());
        source.push_str(code);
        source.push('\n');
    }
    source.push_str("}\n");
    let parse = ebe_syntax::parse(&source);
    let mut questions: Vec<usize> = Vec::new();
    for node in parse.syntax().descendants().filter(|n| n.kind() == TRY_EXPR) {
        let owners = node
            .ancestors()
            .skip(1)
            .take_while(|a| a.kind() != SOURCE_FILE)
            .filter(|a| matches!(a.kind(), CLOSURE_EXPR | FN))
            .count();
        if owners != 1 {
            continue;
        }
        if let Some(q) = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == QUESTION)
        {
            questions.push(usize::from(q.text_range().start()));
        }
    }
    // from the last, so that the earlier places stay where they are
    questions.sort_unstable_by(|a, b| b.cmp(a));
    for offset in questions {
        let line = starts.partition_point(|s| *s <= offset) - 1;
        let column = offset - starts[line];
        body[line].2.replace_range(column..column + 1, ".unwrap()");
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from)
        .map_err(|e| format!("cannot read {}: {e}", from.display()))?
        .flatten()
    {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_tree(&path, &target)?;
        } else if !path.to_string_lossy().ends_with("_test.ebe") {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("cannot copy {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Put the project's other folders (`assets`, `native`, `testdata`, ...) beside the copied
/// `src`, so `include_bytes("../assets/...")` in the sources finds the same file. Linked
/// where the system allows it, copied otherwise.
fn link_folders(root: &Path, dir: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(root)
        .map_err(|e| format!("cannot read {}: {e}", root.display()))?
        .flatten()
    {
        let path = entry.path();
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if !path.is_dir() || text == "src" || text == "target" || text.starts_with('.') {
            continue;
        }
        let target = dir.join(&name);
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => continue,
            // a copy from an earlier run, where linking failed: copy it afresh
            Ok(_) => std::fs::remove_dir_all(&target)
                .map_err(|e| format!("cannot remove {}: {e}", target.display()))?,
            Err(_) => {}
        }
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&path, &target).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&path, &target).is_ok();
        #[cfg(not(any(unix, windows)))]
        let linked = false;
        if !linked {
            copy_tree(&path, &target)?;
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
    let text = std::fs::read_to_string(root.join("ebe.toml"))
        .map_err(|e| format!("cannot read ebe.toml: {e}"))?;
    let mut doc: toml_edit::DocumentMut =
        text.parse().map_err(|e| format!("invalid ebe.toml: {e}"))?;
    for section in ["dependencies", "dev-dependencies"] {
        let Some(deps) = doc.get_mut(section).and_then(|d| d.as_table_like_mut()) else { continue };
        for (_, dep) in deps.iter_mut() {
            if let Some(table) = dep.as_table_like_mut()
                && let Some(path) = table.get("path").and_then(|p| p.as_str()).map(str::to_string)
            {
                let absolute = root.join(&path);
                table.insert(
                    "path",
                    toml_edit::value(absolute.to_string_lossy().replace('\\', "/")),
                );
            }
        }
    }
    rewrite_relative_paths(&mut doc, root);
    // warnings in examples are dropped, so none of them may be denied
    doc.remove("lints");
    std::fs::write(dir.join("ebe.toml"), doc.to_string()).map_err(|e| e.to_string())?;
    let lock = root.join(ebe_engine::deps::LOCKFILE);
    if lock.is_file() {
        std::fs::copy(&lock, dir.join(ebe_engine::deps::LOCKFILE)).map_err(|e| e.to_string())?;
    }
    copy_tree(&root.join("src"), &dir.join("src"))?;
    link_folders(root, &dir)?;
    let packages = ebe_engine::read_manifest(root)
        .map(|m| {
            std::iter::once(m.package.name.clone())
                .chain(m.dependencies.keys().cloned())
                .chain(m.dev_dependencies.keys().filter(|k| **k != m.package.name).cloned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mapping = write_tests(&dir, examples, &packages)?;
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
    fn rewrite_array(
        table: &mut dyn toml_edit::TableLike,
        key: &str,
        abs: &dyn Fn(&str) -> String,
    ) {
        if let Some(arr) = table.get_mut(key).and_then(|v| v.as_array_mut()) {
            for item in arr.iter_mut() {
                if let Some(s) = item.as_str().map(str::to_string) {
                    *item = toml_edit::Value::from(abs(&s));
                }
            }
        }
    }
    fn rewrite_source_cflags(table: &mut dyn toml_edit::TableLike, abs: &dyn Fn(&str) -> String) {
        // the keys name sources, as `sources` does, so they are rewritten with them
        let Some(cflags) = table.get_mut("source_cflags").and_then(|v| v.as_table_like_mut())
        else {
            return;
        };
        let keys: Vec<String> = cflags.iter().map(|(key, _)| key.to_string()).collect();
        for key in keys {
            let absolute = abs(&key);
            if absolute != key
                && let Some(value) = cflags.remove(&key)
            {
                cflags.insert(&absolute, value);
            }
        }
    }
    fn rewrite_native_section(table: &mut dyn toml_edit::TableLike, abs: &dyn Fn(&str) -> String) {
        for key in ["sources", "include", "pkg_config_path"] {
            rewrite_array(table, key, abs);
        }
        rewrite_source_cflags(table, abs);
    }
    fn rewrite_native(table: &mut dyn toml_edit::TableLike, abs: &dyn Fn(&str) -> String) {
        rewrite_native_section(table, abs);
        for sub in ["desktop", "apple", "macos", "linux", "windows", "emscripten", "ios", "android"]
        {
            if let Some(t) = table.get_mut(sub).and_then(|v| v.as_table_like_mut()) {
                rewrite_native_section(t, abs);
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
                    && let Some(src) =
                        inline.get("src").and_then(|v| v.as_str()).map(str::to_string)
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
        let end = if end_line == line {
            start + (end_col - col) as u32
        } else {
            offset_of(&original, origin.line + 1, 0).saturating_sub(1)
        };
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
    let notes = d
        .notes
        .into_iter()
        .filter_map(|(span, message)| place(span).map(|(_, span)| (span, message)))
        .collect();
    // the places of a fix are those of the copy
    Some(ebe_daemon::proto::WireDiagnostic {
        path: root.join(file),
        span,
        notes,
        fix: Vec::new(),
        ..d
    })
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
    fn examples_follow_the_markdown_of_their_comment() {
        // an indented block is an example, as it is on the pages; a fence the comment does
        // not close, or one in a `////` comment, is not
        let text = "/// Adds.\n///\n///     let x = 1;\n///     assert_eq(x, 1);\n///\n/// ```\n/// never closed\npub fn add() {}\n\n//// ```\n//// let y = 2;\n//// ```\n";
        let found = extract("src/math.ebe", text);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].line, 3);
        let code: Vec<(usize, usize, &str)> =
            found[0].code.iter().map(|(l, c, s)| (*l, *c, s.as_str())).collect();
        assert_eq!(code, [(3, 8, "let x = 1;"), (4, 8, "assert_eq(x, 1);")]);
    }

    #[test]
    fn packages_need_no_use_and_questions_unwrap() {
        let example = Example {
            rel: "src/a.ebe".into(),
            line: 1,
            code: vec![
                (2, 4, "let w = raylib::open(\"a?\")?;".into()),
                (3, 4, "let f = |x: i32| -> Result<i32, str> { Ok(x?) };".into()),
                (4, 4, "core::io::print(w.size()?.width);".into()),
            ],
            ignore: false,
            no_run: false,
            should_panic: false,
            output: None,
        };
        let (text, _) = generate(&example, &["raylib".to_string(), "lua".to_string()]);
        assert_eq!(
            text,
            "use raylib;\n#[test]\nfn doc_a_line_1() {\n    let w = raylib::open(\"a?\").unwrap();\n    let f = |x: i32| -> Result<i32, str> { Ok(x?) };\n    core::io::print(w.size().unwrap().width);\n}\n"
        );
        let imported = Example {
            code: vec![(2, 4, "use raylib;".into()), (3, 4, "raylib::open();".into())],
            ..example
        };
        let (text, _) = generate(&imported, &["raylib".to_string()]);
        assert!(text.starts_with("use raylib;\n#[test]"), "{text}");
    }

    #[test]
    fn items_go_before_the_test() {
        let example = Example {
            rel: "src/a.ebe".into(),
            line: 1,
            code: vec![
                (2, 4, "#[reflect]".into()),
                (3, 4, "struct Line { id: String }".into()),
                (4, 4, "impl Line {".into()),
                (5, 4, "    fn new() -> Line { Line { id: String::new() } }".into()),
                (6, 4, "}".into()),
                (7, 4, "let line = Line::new();".into()),
                (8, 4, "const N: i32 = 2;".into()),
                (9, 4, "assert(N == 2);".into()),
            ],
            ignore: false,
            no_run: false,
            should_panic: false,
            output: None,
        };
        let (text, origins) = generate(&example, &[]);
        assert_eq!(
            text,
            "#[reflect]\nstruct Line { id: String }\nimpl Line {\n    fn new() -> Line { Line { id: String::new() } }\n}\nconst N: i32 = 2;\n#[test]\nfn doc_a_line_1() {\n    let line = Line::new();\n    assert(N == 2);\n}\n"
        );
        assert_eq!(origins[5].as_ref().map(|o| o.line), Some(8));
    }

    #[test]
    fn arrows_check_values_and_output_is_read() {
        let text = "/// ```\n/// let p = Path::new(\"a/b.ebe\");\n/// p.file_name()  // => Some(\"b.ebe\")\n/// let n = p.len(); // => 7\n/// println(\"hi\");\n/// // Output:\n/// // hi\n/// ```\nfn f() {}\n";
        let found = extract("src/a.ebe", text);
        assert_eq!(found[0].output.as_deref(), Some("hi\n"));
        let (generated, origins) = generate(&found[0], &[]);
        assert!(
            generated.contains("    assert_eq(format(\"{:?}\", (p.file_name())), \"Some(\\\"b.ebe\\\")\", \"the value at src/a.ebe:3\");\n"),
            "{generated}"
        );
        assert!(generated.contains("    let n = p.len();\n    assert_eq(format(\"{:?}\", n), \"7\", \"the value at src/a.ebe:4\");\n"), "{generated}");
        // both lines that come of `let n` are from line 4
        let from: Vec<usize> = origins.iter().flatten().map(|o| o.line).collect();
        assert_eq!(from, [2, 3, 4, 4, 5, 6, 7]);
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
            output: None,
        };
        let (text, origins) = generate(&example, &[]);
        assert_eq!(
            text,
            "use core::Cell;\n#[test]\nfn doc_a_line_1() {\n    let c = Cell::new(1);\n}\n"
        );
        assert_eq!(origins[3].as_ref().map(|o| (o.line, o.shift)), Some((3, 0)));
        let with_main =
            Example { code: vec![(2, 4, "fn main() {}".into())], no_run: true, ..example.clone() };
        let (text, _) = generate(&with_main, &[]);
        assert_eq!(text, "fn main() {}\n#[test]\nfn doc_a_line_1() {\n}\n");
        let with_args =
            Example { code: vec![(2, 4, "fn main(args: Vec<String>) {}".into())], ..example };
        let (text, _) = generate(&with_args, &[]);
        assert_eq!(
            text,
            "fn main(args: Vec<String>) {}\n#[test]\nfn doc_a_line_1() {\n    main(Vec::new());\n}\n"
        );
    }

    #[test]
    fn native_paths_and_source_cflags_are_made_absolute() {
        let text = "[package]\nname = \"p\"\n\n[native.macos]\nsources = [\"native/a.m\"]\n\
                    [native.macos.source_cflags]\n\"native/a.m\" = [\"-fobjc-arc\"]\n";
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        rewrite_relative_paths(&mut doc, Path::new("/repo/pkg"));
        let macos = doc["native"]["macos"].as_table_like().unwrap();
        assert_eq!(macos.get("sources").unwrap()[0].as_str(), Some("/repo/pkg/native/a.m"));
        let flags = macos.get("source_cflags").unwrap().as_table_like().unwrap();
        let keys: Vec<String> = flags.iter().map(|(key, _)| key.to_string()).collect();
        assert_eq!(keys, ["/repo/pkg/native/a.m"]);
    }
}
