//! Coverage of the project's code by its tests (`ebe test --coverage`).
//!
//! A build that counts coverage gives each of the project's functions a counter for each
//! block of its MIR (see `ebe_mir::passes`). Planning the build writes a [CoverageMap] beside
//! the executable, which says the line each block starts on; each test process adds what its
//! functions counted to a file of its own (`EBE_COVERAGE_FILE`). [collect] puts the two
//! together, line by line, and [lcov] and [summary] write the result out.

use std::collections::BTreeMap;
use std::path::Path;

use ebe_mir::Body;
use ebe_mir::mir::Term;
use serde::{Deserialize, Serialize};

/// The name of the map beside the executable of a build that counts coverage.
pub const MAP_FILE: &str = "coverage-map.json";

/// What each function a build counts in is, and where its blocks are.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageMap {
    pub functions: Vec<MappedFn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedFn {
    /// Its linker symbol, which names its counters in what the program writes.
    pub symbol: String,
    /// Its name as written, or how a closure is shown.
    pub name: String,
    /// The file it is in, as the project names it (`src/main.ebe`).
    pub file: String,
    /// The line it starts on.
    pub line: u32,
    /// The lines the statements of each block start on, by the block's number, in order
    /// and each once; none for a block that is no line of its own, such as one that cannot
    /// be reached.
    pub blocks: Vec<Vec<u32>>,
}

impl MappedFn {
    /// Where the function `symbol`'s code `body` is, or `None` when it is in no file.
    pub fn new(symbol: &str, body: &Body) -> Option<MappedFn> {
        let lines = &body.lines;
        let start = *lines.starts.first()?;
        let line_of = |offset: u32| if offset < start { 0 } else { lines.line_of(offset) };
        // every statement of a block runs when the block does, so each line one starts on is
        // a line of the block, not only the first: `let y = x * 2;` and the `y + 1` after it
        let blocks = body
            .blocks
            .iter()
            .map(|block| {
                if block.spans.is_empty() && matches!(block.term, Term::Unreachable) {
                    return Vec::new();
                }
                // where the block ends is a line of it when that is a call, or when the block
                // has nothing else: a jump is written where the code it leaves ends
                let ends = matches!(block.term, Term::Call { .. }) || block.spans.is_empty();
                let mut lines: Vec<u32> = Vec::new();
                for span in block.spans.iter().chain(ends.then_some(&block.term_span)) {
                    let line = line_of(span.0);
                    if line != 0 && !lines.contains(&line) {
                        lines.push(line);
                    }
                }
                lines
            })
            .collect();
        Some(MappedFn {
            symbol: symbol.to_string(),
            name: body.name.clone(),
            file: lines.file.clone(),
            line: line_of(body.span.0),
            blocks,
        })
    }
}

/// How often the lines and functions of one file ran.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileCoverage {
    pub file: String,
    /// The lines with code, and how many times each ran.
    pub lines: BTreeMap<u32, u64>,
    /// Each function by its line and name, and how many times it was called. The instances
    /// of a generic function count together.
    pub functions: BTreeMap<(u32, String), u64>,
}

impl FileCoverage {
    pub fn lines_hit(&self) -> usize {
        self.lines.values().filter(|&&n| n > 0).count()
    }

    pub fn functions_hit(&self) -> usize {
        self.functions.values().filter(|&&n| n > 0).count()
    }
}

/// Put what the map says together with what the programs counted: `counted` holds the
/// contents of the files they wrote, a line for each function that ran, its symbol, how
/// many counters it has, and each counter. A line ran as often as the block on it that ran
/// most; the instances of a generic function, and the runs of different processes, add up.
/// Files come in the order of their names.
pub fn collect(map: &CoverageMap, counted: &[String]) -> Vec<FileCoverage> {
    let mut totals: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for text in counted {
        for line in text.lines() {
            let mut words = line.split(' ');
            let (Some(symbol), Some(_)) = (words.next(), words.next()) else { continue };
            let counts: Vec<u64> = words.filter_map(|w| w.parse().ok()).collect();
            let total = totals.entry(symbol).or_default();
            if total.len() < counts.len() {
                total.resize(counts.len(), 0);
            }
            for (sum, n) in total.iter_mut().zip(counts) {
                *sum += n;
            }
        }
    }
    let mut files: BTreeMap<&str, FileCoverage> = BTreeMap::new();
    for function in &map.functions {
        let file = files.entry(&function.file).or_insert_with(|| FileCoverage {
            file: function.file.clone(),
            ..FileCoverage::default()
        });
        let counts = totals.get(function.symbol.as_str());
        let count = |block: usize| counts.and_then(|c| c.get(block)).copied().unwrap_or(0);
        let mut own: BTreeMap<u32, u64> = BTreeMap::new();
        for (block, lines) in function.blocks.iter().enumerate() {
            for &line in lines.iter().filter(|&&line| line != 0) {
                let most = own.entry(line).or_insert(0);
                *most = (*most).max(count(block));
            }
        }
        for (line, n) in own {
            *file.lines.entry(line).or_insert(0) += n;
        }
        *file.functions.entry((function.line, function.name.clone())).or_insert(0) += count(0);
    }
    files.into_values().collect()
}

/// Leave out the lines that hold no code of their own, given the text of each file
/// (`source` reads one by the name the project gives it): a line with nothing but what
/// closes a block or a call (`}`, `);`, `} else {`), which a block is on only because it ends there,
/// and the line a function starts on when its body starts on a later one. A file that
/// cannot be read is left as it is.
pub fn keep_code_lines(
    map: &CoverageMap,
    files: &mut [FileCoverage],
    source: impl Fn(&str) -> Option<String>,
) {
    for file in files {
        let Some(text) = source(&file.file) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        let text_of =
            |line: u32| lines.get(line.saturating_sub(1) as usize).map_or("", |text| text.trim());
        let closes = |line: u32| {
            let text = text_of(line);
            text.chars().all(|c| matches!(c, '}' | ')' | ']' | ';' | ','))
                || text == "} else {"
                || text == "else {"
        };
        let opens: Vec<u32> = map
            .functions
            .iter()
            .filter(|function| function.file == file.file && text_of(function.line).ends_with('{'))
            .map(|function| function.line)
            .collect();
        file.lines.retain(|&line, _| !closes(line) && !opens.contains(&line));
    }
}

/// The coverage in the LCOV format that editors and coverage services read, with each file
/// by its full path under `root`.
pub fn lcov(root: &Path, files: &[FileCoverage]) -> String {
    let mut out = String::new();
    for file in files {
        out.push_str("TN:\n");
        // the file's own path has `/` between its parts; a path of this system has its own
        let path = file.file.split('/').fold(root.to_path_buf(), |path, part| path.join(part));
        out.push_str(&format!("SF:{}\n", path.display()));
        for (line, name) in file.functions.keys() {
            out.push_str(&format!("FN:{line},{name}\n"));
        }
        for ((_, name), n) in &file.functions {
            out.push_str(&format!("FNDA:{n},{name}\n"));
        }
        out.push_str(&format!("FNF:{}\nFNH:{}\n", file.functions.len(), file.functions_hit()));
        for (line, n) in &file.lines {
            out.push_str(&format!("DA:{line},{n}\n"));
        }
        out.push_str(&format!("LF:{}\nLH:{}\nend_of_record\n", file.lines.len(), file.lines_hit()));
    }
    out
}

/// A table of the share of each file's lines that ran, the lines that did not, and the
/// total.
pub fn summary(files: &[FileCoverage]) -> String {
    let width = files.iter().map(|f| f.file.len()).max().unwrap_or(0).max("total".len());
    let percent =
        |hit: usize, all: usize| if all == 0 { 100.0 } else { hit as f64 * 100.0 / all as f64 };
    let mut out = format!("{:width$}  {:>6}  {:>11}  missed lines\n", "file", "lines", "covered");
    let (mut hit, mut all) = (0, 0);
    for file in files {
        let (h, a) = (file.lines_hit(), file.lines.len());
        hit += h;
        all += a;
        let missed: Vec<u32> =
            file.lines.iter().filter(|(_, n)| **n == 0).map(|(line, _)| *line).collect();
        out.push_str(&format!(
            "{:width$}  {:>5.1}%  {:>11}  {}\n",
            file.file,
            percent(h, a),
            format!("{h}/{a}"),
            ranges(&missed)
        ));
    }
    out.push_str(&format!(
        "{:width$}  {:>5.1}%  {:>11}\n",
        "total",
        percent(hit, all),
        format!("{hit}/{all}")
    ));
    out
}

/// `1, 3-5, 9` for the lines 1, 3, 4, 5 and 9.
fn ranges(lines: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let mut j = i;
        while j + 1 < lines.len() && lines[j + 1] == lines[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            lines[i].to_string()
        } else {
            format!("{}-{}", lines[i], lines[j])
        });
        i = j + 1;
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> CoverageMap {
        let f = |symbol: &str, name: &str, line, blocks: &[u32]| MappedFn {
            symbol: symbol.into(),
            name: name.into(),
            file: "src/main.ebe".into(),
            line,
            blocks: blocks
                .iter()
                .map(|&line| if line == 0 { Vec::new() } else { vec![line] })
                .collect(),
        };
        CoverageMap {
            functions: vec![
                f("a", "pick", 1, &[1, 2, 3, 0, 4]),
                f("b1", "id", 10, &[10, 11]),
                f("b2", "id", 10, &[10, 11]),
                f("c", "never", 20, &[20, 21]),
            ],
        }
    }

    #[test]
    fn lines_take_their_busiest_block_and_runs_add_up() {
        let files = collect(
            &map(),
            &["a 5 2 2 0 0 2\nb1 2 1 1\n".into(), "a 5 1 1 0 0 1\nb2 2 3 0\n".into()],
        );
        assert_eq!(files.len(), 1);
        let lines: Vec<(u32, u64)> = files[0].lines.iter().map(|(l, n)| (*l, *n)).collect();
        assert_eq!(lines, [(1, 3), (2, 3), (3, 0), (4, 3), (10, 4), (11, 1), (20, 0), (21, 0)]);
        let functions: Vec<(&str, u64)> =
            files[0].functions.iter().map(|((_, n), c)| (n.as_str(), *c)).collect();
        assert_eq!(functions, [("pick", 3), ("id", 4), ("never", 0)]);
        assert_eq!(
            summary(&files),
            "file           lines      covered  missed lines\n\
             src/main.ebe   62.5%          5/8  3, 20-21\n\
             total          62.5%          5/8\n"
        );
        let lcov = lcov(Path::new("/p"), &files);
        let file = Path::new("/p").join("src").join("main.ebe");
        let start =
            format!("TN:\nSF:{}\nFN:1,pick\nFN:10,id\nFN:20,never\nFNDA:3,pick\n", file.display());
        assert!(lcov.starts_with(&start), "{lcov}");
        assert!(lcov.ends_with("DA:21,0\nLF:8\nLH:5\nend_of_record\n"), "{lcov}");
    }

    /// A block is on every line one of its statements starts on; a line that only closes
    /// one is not code, and neither is the first line of a function whose body is below.
    #[test]
    fn lines_are_those_with_code_of_their_own() {
        let source = "fn add(a: i32, b: i32) -> i32 {\n    if a > 9 {\n        return a - b;\n    }\n    a + b\n}\n\nfn twice(x: i32) -> i32 { x * 2 }\n\nfn never(x: i32) -> i32 {\n    let y = x * 2;\n    y + 1\n}\n";
        let f = |symbol: &str, line, blocks: &[&[u32]]| MappedFn {
            symbol: symbol.into(),
            name: symbol.into(),
            file: "src/main.ebe".into(),
            line,
            blocks: blocks.iter().map(|lines| lines.to_vec()).collect(),
        };
        let map = CoverageMap {
            functions: vec![
                f("add", 1, &[&[1, 2], &[3], &[4], &[5, 6]]),
                f("twice", 8, &[&[8]]),
                f("never", 10, &[&[11, 12, 13]]),
            ],
        };
        let mut files = collect(&map, &["add 4 2 0 2 2\ntwice 1 5\n".into()]);
        let listed = |files: &[FileCoverage]| {
            files[0].lines.iter().map(|(l, n)| (*l, *n)).collect::<Vec<_>>()
        };
        assert_eq!(
            listed(&files),
            [(1, 2), (2, 2), (3, 0), (4, 2), (5, 2), (6, 2), (8, 5), (11, 0), (12, 0), (13, 0)]
        );
        keep_code_lines(&map, &mut files, |file| {
            (file == "src/main.ebe").then(|| source.to_string())
        });
        assert_eq!(listed(&files), [(2, 2), (3, 0), (5, 2), (8, 5), (11, 0), (12, 0)]);
        // a file that cannot be read keeps its lines
        let mut files = collect(&map, &[]);
        keep_code_lines(&map, &mut files, |_| None);
        assert_eq!(files[0].lines.len(), 10);
    }

    #[test]
    fn ranges_join_neighbours() {
        assert_eq!(ranges(&[1, 3, 4, 5, 9]), "1, 3-5, 9");
        assert_eq!(ranges(&[]), "");
    }
}
