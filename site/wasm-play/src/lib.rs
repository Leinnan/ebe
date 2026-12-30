//! WebAssembly compiler frontend for the Ebe browser playground:
//! runs the real `ebe-syntax` parser, `ebe-fmt` formatter, `ebe-sema` type checker
//! (with the embedded `core/` standard library), and `ebe-mir` move checker — 100% offline.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};

use ebe_mir::LangItems;
use ebe_sema::cfg::Features;
use ebe_sema::item_tree::{self, ItemTree};
use ebe_sema::scope::{Env, PackageInput, build_package, package_deps};
use ebe_sema::ty::{Diagnostic, FileId, Severity};
use include_dir::{Dir, include_dir};
use serde::Serialize;
use wasm_bindgen::prelude::*;

static CORE: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../core");

struct BaseState {
    env: Env,
    lang: Option<LangItems>,
    user_file_id: FileId,
    core_packages: usize,
}

static BASE: OnceLock<BaseState> = OnceLock::new();

fn collect_core_files<'a>(dir: &'a Dir<'a>, out: &mut BTreeMap<String, Vec<(String, &'a str)>>) {
    for file in dir.files() {
        let Some(path) = file.path().to_str() else { continue };
        if !path.ends_with(".ebe") || path.ends_with("_test.ebe") {
            continue;
        }
        let Some(src) = file.contents_utf8() else { continue };
        let norm = path.replace('\\', "/");
        let pkg = match norm.rfind('/') {
            Some(i) => format!("core/{}", &norm[..i]),
            None => "core".to_string(),
        };
        out.entry(pkg).or_default().push((norm, src));
    }
    for sub in dir.dirs() {
        collect_core_files(sub, out);
    }
}

fn base_state() -> &'static BaseState {
    BASE.get_or_init(|| {
        let mut by_pkg: BTreeMap<String, Vec<(String, &str)>> = BTreeMap::new();
        collect_core_files(&CORE, &mut by_pkg);

        let mut next_id: u32 = 1;
        let mut trees_by_pkg: BTreeMap<String, Vec<(FileId, ItemTree)>> = BTreeMap::new();
        let mut all_pkgs: BTreeSet<String> = BTreeSet::new();
        all_pkgs.insert(String::new()); // user's root package

        for (pkg, mut files) in by_pkg {
            files.sort_by(|a, b| a.0.cmp(&b.0));
            all_pkgs.insert(pkg.clone());
            let mut items = Vec::with_capacity(files.len());
            for (_name, src) in files {
                let id = FileId(next_id);
                next_id += 1;
                let parsed = ebe_syntax::parse(src);
                let tree = item_tree::lower(&parsed.tree(), Features::none());
                items.push((id, tree));
            }
            trees_by_pkg.insert(pkg, items);
        }

        // Topological sort of core packages based on their `use` declarations.
        let mut deps_map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut rev_deps: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut indegree: BTreeMap<String, usize> = BTreeMap::new();

        for (pkg, items) in &trees_by_pkg {
            let refs: Vec<&ItemTree> = items.iter().map(|(_, t)| t).collect();
            let deps: BTreeSet<String> = package_deps(pkg, &refs, &all_pkgs, None)
                .into_iter()
                .filter(|d| trees_by_pkg.contains_key(d))
                .collect();
            indegree.insert(pkg.clone(), deps.len());
            for dep in &deps {
                rev_deps.entry(dep.clone()).or_default().push(pkg.clone());
            }
            deps_map.insert(pkg.clone(), deps);
        }

        let mut queue: VecDeque<String> = indegree
            .iter()
            .filter_map(|(pkg, &deg)| (deg == 0).then(|| pkg.clone()))
            .collect();
        let mut order: Vec<String> = Vec::with_capacity(trees_by_pkg.len());
        while let Some(pkg) = queue.pop_front() {
            order.push(pkg.clone());
            if let Some(dependents) = rev_deps.get(&pkg) {
                for dep in dependents {
                    if let Some(deg) = indegree.get_mut(dep) {
                        *deg -= 1;
                        if *deg == 0 {
                            queue.push_back(dep.clone());
                        }
                    }
                }
            }
        }
        // Append any remaining packages (in case of a cycle) deterministically.
        for pkg in trees_by_pkg.keys() {
            if !order.contains(pkg) {
                order.push(pkg.clone());
            }
        }

        let mut env = Env::new(all_pkgs);
        for pkg in &order {
            if let Some(items) = trees_by_pkg.get(pkg) {
                let input = PackageInput {
                    path: pkg.clone(),
                    files: items.iter().map(|(id, t)| (*id, t)).collect(),
                    owner: "core".to_string(),
                    visible_roots: None,
                    test_files: BTreeSet::new(),
                    binaries: BTreeMap::new(),
                    features: Features::default(),
                    dev_roots: BTreeSet::new(),
                    names_project: false,
                    openapi_imports: BTreeMap::new(),
                    known: BTreeMap::new(),
                };
                let scope = build_package(&input, &env);
                env.insert(Arc::new(scope));
            }
        }

        let lang = LangItems::find(&env);
        let core_packages = order.len();
        BaseState { env, lang, user_file_id: FileId(next_id), core_packages }
    })
}

struct LineIndex {
    starts: Vec<u32>,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i as u32 + 1));
        Self { starts }
    }

    fn line_col(&self, offset: u32) -> (u32, u32) {
        let line_idx = self.starts.partition_point(|&s| s <= offset).saturating_sub(1);
        let col = offset.saturating_sub(self.starts[line_idx]) + 1;
        (line_idx as u32 + 1, col)
    }
}

#[derive(Serialize)]
struct JsNote {
    line: u32,
    col: u32,
    message: String,
}

#[derive(Serialize)]
struct JsDiagnostic {
    severity: &'static str,
    stage: &'static str,
    code: Option<String>,
    message: String,
    start: u32,
    end: u32,
    line: u32,
    col: u32,
    end_line: u32,
    end_col: u32,
    notes: Vec<JsNote>,
}

#[derive(Serialize)]
struct JsTypeSpan {
    start: u32,
    end: u32,
    ty: String,
}

#[derive(Serialize)]
struct JsSymbol {
    name: String,
    kind: &'static str,
    detail: String,
    line: u32,
}

#[derive(Serialize)]
struct CheckResult {
    diagnostics: Vec<JsDiagnostic>,
    types: Vec<JsTypeSpan>,
    symbols: Vec<JsSymbol>,
    core_packages: usize,
}

#[derive(Serialize)]
struct FormatResult {
    ok: bool,
    formatted: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct InitResult {
    core_packages: usize,
}

fn push_diag(
    out: &mut Vec<JsDiagnostic>,
    diag: &Diagnostic,
    stage: &'static str,
    lines: &LineIndex,
) {
    let (line, col) = lines.line_col(diag.span.0);
    let (end_line, end_col) = lines.line_col(diag.span.1.max(diag.span.0));
    let notes = diag
        .notes
        .iter()
        .map(|(sp, msg)| {
            let (nl, nc) = lines.line_col(sp.0);
            JsNote { line: nl, col: nc, message: msg.clone() }
        })
        .collect();
    out.push(JsDiagnostic {
        severity: match diag.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        },
        stage,
        code: diag.code.map(|c| c.as_str().to_string()),
        message: diag.message.clone(),
        start: diag.span.0,
        end: diag.span.1,
        line,
        col,
        end_line,
        end_col,
        notes,
    });
}

/// Pre-warm the embedded `core/` environment once.
#[wasm_bindgen]
pub fn init_core() -> String {
    let base = base_state();
    serde_json::to_string(&InitResult { core_packages: base.core_packages })
        .unwrap_or_else(|_| r#"{"core_packages":0}"#.to_string())
}

/// Parse, resolve, type-check, and MIR move-check a single Ebe source file.
#[wasm_bindgen]
pub fn check_source(source: &str) -> String {
    let base = base_state();
    let lines = LineIndex::new(source);
    let mut diagnostics: Vec<JsDiagnostic> = Vec::new();

    let parsed = ebe_syntax::parse(source);
    for err in &parsed.errors {
        let start: u32 = err.range.start().into();
        let end: u32 = err.range.end().into();
        let (line, col) = lines.line_col(start);
        let (end_line, end_col) = lines.line_col(end.max(start));
        diagnostics.push(JsDiagnostic {
            severity: "error",
            stage: "syntax",
            code: Some("syntax".to_string()),
            message: err.message.clone(),
            start,
            end,
            line,
            col,
            end_line,
            end_col,
            notes: Vec::new(),
        });
    }

    let tree = parsed.tree();
    let item_tree = item_tree::lower(&tree, Features::none());
    for d in &item_tree.diagnostics {
        push_diag(&mut diagnostics, d, "sema", &lines);
    }

    let mut env = base.env.clone();
    let input = PackageInput {
        path: String::new(),
        files: vec![(base.user_file_id, &item_tree)],
        owner: String::new(),
        visible_roots: None,
        test_files: BTreeSet::new(),
        binaries: BTreeMap::new(),
        features: Features::default(),
        dev_roots: BTreeSet::new(),
        names_project: false,
        openapi_imports: BTreeMap::new(),
        known: BTreeMap::new(),
    };
    let scope = build_package(&input, &env);
    for (_, d) in &scope.diagnostics {
        push_diag(&mut diagnostics, d, "sema", &lines);
    }

    // Collect top-level symbols from the user package for the live outline.
    let mut symbols: Vec<JsSymbol> = Vec::new();
    for (id, sig) in &scope.fns {
        let line = scope
            .def_info
            .get(id)
            .map(|info| lines.line_col(info.name_span.0).0)
            .unwrap_or(1);
        let params: Vec<String> = sig
            .params
            .iter()
            .map(|(n, ty)| format!("{n}: {}", env.display(ty, &sig.generics)))
            .collect();
        let ret = env.display(&sig.ret, &sig.generics);
        let detail = if ret == "()" {
            format!("fn {}({})", sig.name, params.join(", "))
        } else {
            format!("fn {}({}) -> {ret}", sig.name, params.join(", "))
        };
        symbols.push(JsSymbol { name: sig.name.clone(), kind: "fn", detail, line });
    }
    for (id, adt) in &scope.adts {
        let line = scope
            .def_info
            .get(id)
            .map(|info| lines.line_col(info.name_span.0).0)
            .unwrap_or(1);
        let kind = match adt.kind {
            ebe_sema::scope::AdtKind::Struct(_) => "struct",
            ebe_sema::scope::AdtKind::Enum(_) => "enum",
        };
        symbols.push(JsSymbol {
            name: adt.name.clone(),
            kind,
            detail: format!("{kind} {}", adt.name),
            line,
        });
    }
    for (id, tr) in &scope.traits {
        let line = scope
            .def_info
            .get(id)
            .map(|info| lines.line_col(info.name_span.0).0)
            .unwrap_or(1);
        symbols.push(JsSymbol {
            name: tr.name.clone(),
            kind: "trait",
            detail: format!("trait {}", tr.name),
            line,
        });
    }
    symbols.sort_by_key(|s| s.line);

    env.insert(Arc::new(scope));

    let check = ebe_sema::check_file_for_ide(base.user_file_id, &tree, &env, &ebe_sema::no_includes);
    for d in &check.diagnostics {
        push_diag(&mut diagnostics, d, "type", &lines);
    }

    // Run real MIR lowering + move checking when there are no hard syntax errors.
    if parsed.errors.is_empty() {
        let mir_src = ebe_mir::Source::new("src/main.ebe", source);
        for body in &check.bodies {
            let (_mir, mir_diags, _pending) =
                ebe_mir::lower_with_lang(body, &env, &mir_src, base.lang.as_ref());
            for d in &mir_diags {
                push_diag(&mut diagnostics, d, "move", &lines);
            }
        }
    }

    // Compact expression types sorted narrowest-span first for instant hover/cursor lookup.
    let mut types: Vec<JsTypeSpan> = check
        .types
        .iter()
        .filter(|(sp, ty)| sp.1 > sp.0 && !matches!(ty, ebe_sema::ty::Ty::Error))
        .map(|(sp, ty)| JsTypeSpan {
            start: sp.0,
            end: sp.1,
            ty: env.display(ty, &[]),
        })
        .collect();
    types.sort_by_key(|t| (t.end.saturating_sub(t.start), t.start));

    diagnostics.sort_by_key(|d| (d.start, d.end));

    serde_json::to_string(&CheckResult {
        diagnostics,
        types,
        symbols,
        core_packages: base.core_packages,
    })
    .unwrap_or_else(|_| r#"{"diagnostics":[],"types":[],"symbols":[],"core_packages":0}"#.to_string())
}

/// Format an Ebe source file with `ebe-fmt`.
#[wasm_bindgen]
pub fn format_source(source: &str) -> String {
    let parsed = ebe_syntax::parse(source);
    if !parsed.errors.is_empty() {
        let first = &parsed.errors[0];
        return serde_json::to_string(&FormatResult {
            ok: false,
            formatted: None,
            error: Some(format!("Cannot format while syntax errors exist: {}", first.message)),
        })
        .unwrap_or_default();
    }
    let formatted = ebe_fmt::format(&parsed.syntax());
    serde_json::to_string(&FormatResult { ok: true, formatted: Some(formatted), error: None })
        .unwrap_or_default()
}
