//! The code examples in a doc comment, as every tool sees them: `ebe test --doc` builds
//! them, `ebe doc` shows them and the editor's hover shows them too, so all of them read a
//! comment's code blocks here.
//!
//! A code block holds Ebe unless its fence names another language: no info string, `ebe`,
//! and the words `ignore`, `no_run` and `should_panic` (which say how `ebe test --doc`
//! treats it) are Ebe; an indented block is Ebe too. A line of an example that starts with
//! `# ` (or is a lone `#`) is built but not shown.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// What a code block's fence says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fence {
    /// The block holds Ebe.
    pub ebe: bool,
    /// `ebe test --doc` leaves the example out.
    pub ignore: bool,
    /// `ebe test --doc` only builds it.
    pub no_run: bool,
    /// The example passes only by panicking.
    pub should_panic: bool,
    /// `file="examples/blink.ebe"`: the block shows a file of the package (or, with
    /// [Fence::region], part of it) in place of code of its own.
    pub file: Option<String>,
    /// `region="open"`: the lines of [Fence::file] between `// region: open` and
    /// `// endregion`.
    pub region: Option<String>,
    /// `from="examples/blink.ebe"`: the code was taken from that file ([expand_snippets]
    /// writes it); the pages say where it comes from.
    pub from: Option<String>,
}

impl Fence {
    /// The fence of an info string: the text after the opening backticks.
    pub fn parse(info: &str) -> Fence {
        let words: Vec<&str> =
            info.split([',', ' ', '\t']).map(str::trim).filter(|w| !w.is_empty()).collect();
        let mut fence = Fence { ebe: true, ..Fence::default() };
        for word in &words {
            if let Some((key, value)) = word.split_once('=') {
                let value = value.trim_matches('"').to_string();
                match key {
                    "file" => fence.file = Some(value),
                    "region" => fence.region = Some(value),
                    "from" => fence.from = Some(value),
                    _ => fence.ebe = false,
                }
                continue;
            }
            match *word {
                "ebe" => {}
                "ignore" => fence.ignore = true,
                "no_run" => fence.no_run = true,
                "should_panic" => fence.should_panic = true,
                _ => fence.ebe = false,
            }
        }
        fence
    }

    /// The block shows code from a file of the package, not code of its own: it is not a test.
    pub fn is_snippet(&self) -> bool {
        self.file.is_some() || self.from.is_some()
    }
}

/// One code block of a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub fence: Fence,
    /// Written by indenting it, not between fences.
    pub indented: bool,
    /// The block in the text, fences included.
    pub range: Range<usize>,
    /// Each line of code in the text, without its line break (and, in an indented block,
    /// without the indentation that makes it code).
    pub lines: Vec<Range<usize>>,
    /// A fenced block has its closing fence; one that runs to the end of the comment does
    /// not (an indented block is always closed).
    pub closed: bool,
}

const MARKDOWN: Options = Options::ENABLE_TABLES.union(Options::ENABLE_STRIKETHROUGH);

/// The code blocks of a comment's text, in order.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut open: Option<Block> = None;
    for (event, range) in Parser::new_ext(text, MARKDOWN).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let (fence, indented) = match &kind {
                    CodeBlockKind::Indented => (Fence { ebe: true, ..Fence::default() }, true),
                    CodeBlockKind::Fenced(info) => (Fence::parse(info), false),
                };
                let closed = indented || {
                    let source = text[range.clone()].trim_end_matches(['\n', '\r']);
                    let mut lines = source.lines();
                    let first = lines.next();
                    let last = lines.next_back();
                    let marker = |l: &str| {
                        let t = l.trim_start();
                        t.starts_with("```") || t.starts_with("~~~")
                    };
                    first.is_some() && last.is_some_and(marker)
                };
                open = Some(Block { fence, indented, range, lines: Vec::new(), closed });
            }
            Event::Text(_) => {
                if let Some(block) = &mut open {
                    // one text event can hold several lines: split it at its line breaks
                    let mut at = range.start;
                    for piece in text[range.clone()].split_inclusive('\n') {
                        let body = piece.trim_end_matches(['\n', '\r']);
                        block.lines.push(at..at + body.len());
                        at += piece.len();
                    }
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(block) = open.take() {
                    out.push(block);
                }
            }
            _ => {}
        }
    }
    out
}

/// A comment's blocks that take their code from a file (`file="examples/blink.ebe"`, maybe
/// with `region="open"`), with the code put in: ```` ```ebe from="examples/blink.ebe" ````.
/// `read` gives a file of the package by its path from the package's directory. Gives the
/// text and what could not be done, one message each.
pub fn expand_snippets(
    text: &str,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut problems = Vec::new();
    let mut at = 0;
    for block in blocks(text) {
        let Some(file) = block.fence.file.clone() else { continue };
        let inside = !file.is_empty()
            && !file.starts_with('/')
            && !file.contains('\\')
            && !file.contains(':')
            && file.split('/').all(|part| part != ".." && !part.is_empty());
        if !inside {
            problems.push(format!("the example file `{file}` is not a path inside the package"));
            continue;
        }
        let source = match read(&file) {
            Ok(source) => source,
            Err(e) => {
                problems.push(format!("cannot show the example file `{file}`: {e}"));
                continue;
            }
        };
        let Some(code) = region(&source, block.fence.region.as_deref()) else {
            let name = block.fence.region.as_deref().unwrap_or_default();
            problems.push(format!("the example file `{file}` has no region `{name}` (`// region: {name}` … `// endregion`)"));
            continue;
        };
        let place = match &block.fence.region {
            Some(name) => format!("from=\"{file}\" region=\"{name}\""),
            None => format!("from=\"{file}\""),
        };
        out.push_str(&text[at..block.range.start]);
        out.push_str(&format!("```ebe {place}\n{code}```"));
        if text[block.range.clone()].ends_with('\n') {
            out.push('\n');
        }
        at = block.range.end;
    }
    out.push_str(&text[at..]);
    (out, problems)
}

/// Whether a line marks where a region starts (`// region: name`) or ends (`// endregion`).
pub fn is_region_marker(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("// region:") || t.starts_with("// endregion")
}

/// The lines of a file a snippet shows: those of the region `name` (or all), without the
/// region markers and with the indentation they share taken off, each ending in a break.
fn region(source: &str, name: Option<&str>) -> Option<String> {
    let lines: Vec<&str> = source.lines().collect();
    let chosen: &[&str] = match name {
        None => &lines,
        Some(name) => {
            let start = lines.iter().position(|l| {
                l.trim_start().strip_prefix("// region:").is_some_and(|n| n.trim() == name)
            })?;
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with("// endregion"))
                .map_or(lines.len(), |e| start + 1 + e);
            &lines[start + 1..end]
        }
    };
    let kept: Vec<&str> = chosen.iter().copied().filter(|l| !is_region_marker(l)).collect();
    let indent = kept
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    Some(
        kept.iter()
            .map(|l| format!("{}\n", if l.len() >= indent { &l[indent..] } else { l.trim_start() }))
            .collect(),
    )
}

/// The code of a line that is built but not shown (`# let x = 1;`, or a lone `#`), with its
/// indentation; `None` for a line that is shown.
pub fn hidden(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let lead = &line[..line.len() - trimmed.len()];
    if trimmed == "#" {
        Some(String::new())
    } else {
        trimmed.strip_prefix("# ").map(|rest| format!("{lead}{rest}"))
    }
}

/// An example's code without the lines that are not shown, each line ending in a break.
pub fn shown(code: &str) -> String {
    code.lines().filter(|line| hidden(line).is_none()).map(|line| format!("{line}\n")).collect()
}

/// An example's code and what it says it prints: a closing comment that starts with a line
/// `// Output:`, whose other lines (`// text`, or `//` for an empty one) are the lines
/// printed. Gives the code before that comment and the printed lines, each ending in a break.
pub fn split_output(code: &str) -> (String, Option<String>) {
    let lines: Vec<&str> = code.lines().collect();
    let Some(at) = lines.iter().rposition(|l| l.trim() == "// Output:") else {
        return (code.to_string(), None);
    };
    let rest = &lines[at + 1..];
    if !rest.iter().all(|l| l.trim().is_empty() || l.trim_start().starts_with("//")) {
        return (code.to_string(), None);
    }
    let mut printed: Vec<&str> = rest
        .iter()
        .map(|l| {
            let t = l.trim_start();
            let t = t.strip_prefix("//").unwrap_or(t);
            t.strip_prefix(' ').unwrap_or(t)
        })
        .collect();
    while printed.last().is_some_and(|l| l.trim().is_empty()) {
        printed.pop();
    }
    let mut before: Vec<&str> = lines[..at].to_vec();
    while before.last().is_some_and(|l| l.trim().is_empty()) {
        before.pop();
    }
    let join = |ls: &[&str]| ls.iter().map(|l| format!("{l}\n")).collect::<String>();
    (join(&before), Some(join(&printed)))
}

/// Whether what a program printed is what an example says it prints: the same lines, apart
/// from spaces at their ends and empty lines at the end.
pub fn same_output(printed: &str, expected: &str) -> bool {
    fn tidy(text: &str) -> Vec<&str> {
        let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines
    }
    tidy(printed) == tidy(expected)
}

/// The code of a block, each line ending in a break.
pub fn code(text: &str, block: &Block) -> String {
    block.lines.iter().map(|r| format!("{}\n", &text[r.clone()])).collect()
}

/// How a block of Ebe is shown in Markdown: a ```` ```ebe ```` fence without the hidden
/// lines. `None` for a block of another language, which stays as written.
pub fn display_block(text: &str, block: &Block) -> Option<String> {
    // a block that is to show a file stays as written until [expand_snippets] fills it
    if !block.fence.ebe || block.fence.file.is_some() {
        return None;
    }
    let (code, printed) = split_output(&shown(&code(text, block)));
    let mut out = format!("```ebe\n{code}```");
    if let Some(printed) = printed {
        out.push_str(&format!("\n\nOutput:\n\n```text\n{printed}```"));
    }
    if text[block.range.clone()].ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// A doc comment as it is shown where Markdown is read as it is, as in an editor's hover:
/// every block of Ebe becomes a ```` ```ebe ```` fence without its hidden lines.
pub fn for_display(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for block in blocks(text) {
        if let Some(shown) = display_block(text, &block) {
            out.push_str(&text[at..block.range.start]);
            out.push_str(&shown);
            at = block.range.end;
        }
    }
    out.push_str(&text[at..]);
    out
}

// What `ebe test --doc` makes of a file's examples, which editors offer to run too.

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
    /// What the example says it prints, in a closing `// Output:` comment.
    pub output: Option<String>,
}

/// The examples in the doc comments of a file's text.
pub fn extract(rel: &str, text: &str) -> Vec<Example> {
    let mut out = Vec::new();
    // the lines of one comment: their line (from 1), the byte column their text starts at,
    // and the text after the marker
    let mut run: Vec<(usize, usize, &str)> = Vec::new();
    let mut marker_of_run = "";
    for (index, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        let rest = &line[indent..];
        let marker = if rest.starts_with("///") && !rest.starts_with("////") {
            "///"
        } else if rest.starts_with("//!") {
            "//!"
        } else {
            ""
        };
        if marker != marker_of_run || marker.is_empty() {
            comment_examples(rel, &run, &mut out);
            run.clear();
            marker_of_run = marker;
        }
        if marker.is_empty() {
            continue;
        }
        let mut start = indent + 3;
        if line[start..].starts_with(' ') {
            start += 1;
        }
        run.push((index + 1, start, &line[start..]));
    }
    comment_examples(rel, &run, &mut out);
    out
}

/// The examples of one doc comment, given as its lines.
fn comment_examples(rel: &str, run: &[(usize, usize, &str)], out: &mut Vec<Example>) {
    if run.is_empty() {
        return;
    }
    let mut comment = String::new();
    let mut starts = Vec::with_capacity(run.len());
    for (_, _, content) in run {
        starts.push(comment.len());
        comment.push_str(content);
        comment.push('\n');
    }
    for block in blocks(&comment) {
        // a block of another language, or one the comment does not close, is not an example
        // a block that shows a file of the package is that file's to test
        if !block.fence.ebe || !block.closed || block.fence.is_snippet() {
            continue;
        }
        let at = |offset: usize| starts.partition_point(|s| *s <= offset).saturating_sub(1);
        let opening = run[at(block.range.start)].0;
        let mut code = Vec::new();
        for range in &block.lines {
            let i = at(range.start);
            let (number, column, _) = run[i];
            let column = column + (range.start - starts[i]);
            let content = &comment[range.clone()];
            // `# ` hides a line from the documentation, not from the example
            match hidden(content) {
                Some(hidden) if hidden.is_empty() => code.push((number, column, String::new())),
                Some(hidden) => code.push((number, column + 2, hidden)),
                None => code.push((number, column, content.to_string())),
            }
        }
        if code.iter().all(|(_, _, c)| c.trim().is_empty()) {
            continue;
        }
        let all: String = code.iter().map(|(_, _, c)| format!("{c}\n")).collect();
        let output = split_output(&all).1;
        out.push(Example {
            rel: rel.to_string(),
            line: opening,
            code,
            ignore: block.fence.ignore,
            no_run: block.fence.no_run,
            should_panic: block.fence.should_panic,
            output,
        });
    }
}

/// The test name encodes the source path and fence line, so equal basenames can share a package.
pub fn test_function(example: &Example) -> String {
    use std::fmt::Write as _;

    let path = example
        .rel
        .strip_prefix("src/")
        .or_else(|| example.rel.strip_prefix("core/"))
        .unwrap_or(&example.rel);
    let path = path.strip_suffix(".ebe").unwrap_or(path);
    let mut name = String::from("doc_");
    for byte in path.bytes() {
        match byte {
            b'/' => name.push_str("__"),
            byte if byte.is_ascii_alphanumeric() => name.push(char::from(byte)),
            byte => write!(name, "_{byte:02x}").expect("writing to a string"),
        }
    }
    write!(name, "_line_{}", example.line).expect("writing to a string");
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fence_holds_ebe_unless_it_names_another_language() {
        assert!(Fence::parse("").ebe);
        assert!(Fence::parse("ebe").ebe);
        assert!(Fence::parse("ebe, no_run").no_run);
        assert!(Fence::parse("should_panic").should_panic);
        assert!(!Fence::parse("toml").ebe);
        assert!(!Fence::parse("ebe text").ebe);
    }

    #[test]
    fn blocks_give_their_lines_and_whether_they_close() {
        let text = "Adds.\n\n```\nlet a = 1;\n# let b = 2;\n```\n\n```text\nhi\n```\n\n```\nopen";
        let found = blocks(text);
        assert_eq!(found.len(), 3);
        assert_eq!(code(text, &found[0]), "let a = 1;\n# let b = 2;\n");
        assert!(found[0].closed && found[0].fence.ebe);
        assert!(!found[1].fence.ebe);
        assert!(!found[2].closed);
    }

    #[test]
    fn an_indented_block_is_ebe_without_its_indentation() {
        let text = "Adds.\n\n    let a = 1;\n    a + 2\n\nDone.";
        let found = blocks(text);
        assert_eq!(found.len(), 1);
        assert!(found[0].indented && found[0].fence.ebe && found[0].closed);
        assert_eq!(code(text, &found[0]), "let a = 1;\na + 2\n");
    }

    #[test]
    fn snippets_take_their_code_from_a_region_of_a_file() {
        let file = "//! Blinks.\nfn main() {\n    // region: open\n    let w = open();\n    // region: inner\n    w.show();\n    // endregion\n    // endregion\n}\n";
        let read = |path: &str| {
            if path == "examples/blink.ebe" {
                Ok(file.to_string())
            } else {
                Err("not found".to_string())
            }
        };
        let text = "Opens.\n\n```ebe file=\"examples/blink.ebe\" region=\"open\"\n```\n\nDone.";
        let (expanded, problems) = expand_snippets(text, &read);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            expanded,
            "Opens.\n\n```ebe from=\"examples/blink.ebe\" region=\"open\"\nlet w = open();\nw.show();\n```\n\nDone."
        );
        let fence = &blocks(&expanded)[0].fence;
        assert!(
            fence.ebe && fence.is_snippet() && fence.from.as_deref() == Some("examples/blink.ebe")
        );
        // the whole file, without markers
        let (whole, _) = expand_snippets("```file=examples/blink.ebe\n```", &read);
        assert!(
            whole.contains("fn main() {\n    let w = open();\n    w.show();\n}\n```"),
            "{whole}"
        );
        let (_, problems) = expand_snippets(
            "```file=\"examples/blink.ebe\" region=\"shut\"\n```\n```file=\"../x.ebe\"\n```\n```file=\"examples/gone.ebe\"\n```",
            &read,
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(
            problems[0].contains("no region `shut`")
                && problems[1].contains("not a path inside")
                && problems[2].contains("not found")
        );
    }

    #[test]
    fn an_example_says_what_it_prints() {
        let code = "let x = 2;\nprintln(\"{}\", x);\n\n// Output:\n// 2\n//\n// done\n";
        let (before, printed) = split_output(code);
        assert_eq!(before, "let x = 2;\nprintln(\"{}\", x);\n");
        assert_eq!(printed.as_deref(), Some("2\n\ndone\n"));
        assert_eq!(split_output("// Output:\nprintln(1);\n").1, None);
        assert!(same_output("2  \n\ndone\n\n", "2\n\ndone"));
        assert!(!same_output("3\n", "2\n"));
        let text = "```\nprintln(\"hi\");\n// Output:\n// hi\n```";
        assert_eq!(
            for_display(text),
            "```ebe\nprintln(\"hi\");\n```\n\nOutput:\n\n```text\nhi\n```"
        );
    }

    #[test]
    fn hidden_lines_keep_their_code_and_leave_the_display() {
        assert_eq!(hidden("    # let x = 1;").as_deref(), Some("    let x = 1;"));
        assert_eq!(hidden("#").as_deref(), Some(""));
        assert_eq!(hidden("#[test]"), None);
        let text = "Sum:\n\n```no_run\n# let a = 1;\nprintln(a)\n```\n\n```toml\n# a comment\n```";
        assert_eq!(
            for_display(text),
            "Sum:\n\n```ebe\nprintln(a)\n```\n\n```toml\n# a comment\n```"
        );
    }
}
