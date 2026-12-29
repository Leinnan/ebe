//! Requests an editor makes while code is being written: completion, signature help,
//! the outline of a file, references and rename. Each is one engine query, with offsets
//! turned into the editor's positions and back.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use ebe_engine::{Session, Span};
use ebe_ide::{CompletionKind, Fix, IdeSession};
use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::*;

use super::{Inner, LineIndex, OpenBuffers, file_path};

pub(super) async fn completion(
    inner: &Arc<Inner>,
    params: CompletionParams,
) -> Option<CompletionResponse> {
    let pos = params.text_document_position;
    let path = file_path(&pos.text_document.uri)?;
    let utf8 = inner.utf8();
    let snapshot = inner.snapshot();
    let (mut items, imports) = inner
        .query_named("completion", snapshot.clone(), move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let offset = index.offset(pos.position);
            let items: Vec<_> = session
                .completions(&path, offset)
                .into_iter()
                .map(|c| CompletionItem {
                    // the nearest first: variables, then items, the prelude, keywords
                    sort_text: Some(format!("{}{}", c.rank, c.label)),
                    label: c.label,
                    kind: Some(completion_kind(c.kind)),
                    detail: c.detail,
                    ..CompletionItem::default()
                })
                .collect();
            let imports: Vec<_> = session
                .import_completions(&path, offset)
                .unwrap_or_default()
                .into_iter()
                .filter(|import| !items.iter().any(|item| item.label == import.name))
                .take(64)
                .map(|import| CompletionItem {
                    sort_text: Some(format!("~{} {}", import.name, import.path)),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                        range: index.range(import.replacement),
                        new_text: import.name.clone(),
                    })),
                    additional_text_edits: Some(vec![TextEdit {
                        range: index.range(import.import.0),
                        new_text: import.import.1,
                    }]),
                    label: import.name,
                    detail: Some(import.path),
                    kind: Some(completion_kind(import.kind)),
                    ..CompletionItem::default()
                })
                .collect();
            let imports = (!imports.is_empty()).then(|| (imports, EditSource::new(path, text)));
            Some((items, imports))
        })
        .await
        .flatten()?;
    if let Some((imports, source)) = imports
        && check_edit_sources(inner, &snapshot, [&source]).await.is_ok()
    {
        items.extend(imports);
    }
    Some(CompletionResponse::Array(items))
}

fn completion_kind(kind: CompletionKind) -> CompletionItemKind {
    match kind {
        CompletionKind::Variable => CompletionItemKind::VARIABLE,
        CompletionKind::Function => CompletionItemKind::FUNCTION,
        CompletionKind::Method => CompletionItemKind::METHOD,
        CompletionKind::Field => CompletionItemKind::FIELD,
        CompletionKind::Struct => CompletionItemKind::STRUCT,
        CompletionKind::Enum => CompletionItemKind::ENUM,
        CompletionKind::EnumMember => CompletionItemKind::ENUM_MEMBER,
        CompletionKind::Constant => CompletionItemKind::CONSTANT,
        CompletionKind::Package => CompletionItemKind::MODULE,
        CompletionKind::Keyword => CompletionItemKind::KEYWORD,
        CompletionKind::Trait => CompletionItemKind::INTERFACE,
    }
}

pub(super) async fn signature_help(
    inner: &Arc<Inner>,
    params: SignatureHelpParams,
) -> Option<SignatureHelp> {
    let pos = params.text_document_position_params;
    let path = file_path(&pos.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let help = session.signature_help(&path, offset)?;
            let parameters = help
                .params
                .iter()
                .map(|p| ParameterInformation {
                    label: ParameterLabel::Simple(p.clone()),
                    documentation: None,
                })
                .collect();
            Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label: help.label,
                    documentation: None,
                    parameters: Some(parameters),
                    active_parameter: Some(help.active as u32),
                }],
                active_signature: Some(0),
                active_parameter: Some(help.active as u32),
            })
        })
        .await
        .flatten()
}

/// "Run test" and "Debug" above each `#[test]` function, "Run example" above an example's
/// `main`, and "Run doc test" at each example of a doc comment: commands for the editor, with
/// the project's root and the name `ebe test --exact` or `ebe run --example` takes. An
/// editor gets the ones it said it runs (`clientCommands`), so none that it would show and
/// could not run.
pub(super) async fn code_lens(inner: &Arc<Inner>, params: CodeLensParams) -> Option<Vec<CodeLens>> {
    use super::{DEBUG_TEST, RUN_DOC_TEST, RUN_EXAMPLE, RUN_TEST};
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    let root = inner.shared.engine.root().to_string_lossy().into_owned();
    let runs =
        [RUN_EXAMPLE, RUN_DOC_TEST, RUN_TEST, DEBUG_TEST].map(|command| inner.client_runs(command));
    if !runs.contains(&true) {
        return Some(Vec::new());
    }
    let [run_example, run_doc_test, run_test, debug_test] = runs;
    let titles = inner.clone();
    inner
        .query(move |session| {
            let titled = |icon: &str, title: &str| titles.titled(icon, title);
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let mut out = Vec::new();
            // "Run example" above the `main` of an example
            if run_example && let Some((name, span)) = session.example_in(&path) {
                out.push(CodeLens {
                    range: index.range(span),
                    command: Some(Command {
                        title: titled("play", "Run example"),
                        command: RUN_EXAMPLE.to_string(),
                        arguments: Some(vec![serde_json::json!(root), serde_json::json!(name)]),
                    }),
                    data: None,
                });
            }
            // "Run doc test" at the opening fence of each example in a doc comment, as
            // `ebe test --doc --exact` names it
            if run_doc_test
                && let Some(logical) = session.logical(&path).filter(|l| l.starts_with("src/"))
            {
                let package = session.package_of(&logical);
                let mut line_starts = vec![0usize];
                line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
                for example in ebe_doc_model::examples::extract(&logical, &text)
                    .into_iter()
                    .filter(|e| !e.ignore)
                {
                    let function = ebe_doc_model::examples::test_function(&example);
                    let name = if package.is_empty() {
                        function
                    } else {
                        format!("{}::{function}", package.replace('/', "::"))
                    };
                    let at = line_starts.get(example.line - 1).copied().unwrap_or_default() as u32;
                    let title = if example.no_run {
                        titled("tools", "Build doc test")
                    } else {
                        titled("play", "Run doc test")
                    };
                    out.push(CodeLens {
                        range: index.range((at, at)),
                        command: Some(Command {
                            title,
                            command: RUN_DOC_TEST.to_string(),
                            arguments: Some(vec![serde_json::json!(root), serde_json::json!(name)]),
                        }),
                        data: None,
                    });
                }
            }
            for test in session.tests_in(&path) {
                let range = index.range(test.span);
                let args = Some(vec![serde_json::json!(root), serde_json::json!(test.name)]);
                let run =
                    titled("play", if test.ignored { "Run ignored test" } else { "Run test" });
                if run_test {
                    out.push(CodeLens {
                        range,
                        command: Some(Command {
                            title: run,
                            command: RUN_TEST.to_string(),
                            arguments: args.clone(),
                        }),
                        data: None,
                    });
                }
                if debug_test {
                    out.push(CodeLens {
                        range,
                        command: Some(Command {
                            title: titled("debug-alt", "Debug"),
                            command: DEBUG_TEST.to_string(),
                            arguments: args,
                        }),
                        data: None,
                    });
                }
            }
            Some(out)
        })
        .await
        .flatten()
}

fn symbol_kind(kind: ebe_ide::SymbolKind) -> SymbolKind {
    use ebe_ide::SymbolKind as K;
    match kind {
        K::Function => SymbolKind::FUNCTION,
        K::Method => SymbolKind::METHOD,
        K::Struct => SymbolKind::STRUCT,
        K::Enum => SymbolKind::ENUM,
        K::EnumMember => SymbolKind::ENUM_MEMBER,
        K::Field => SymbolKind::FIELD,
        K::Constant => SymbolKind::CONSTANT,
        K::Trait => SymbolKind::INTERFACE,
        K::TypeAlias => SymbolKind::TYPE_PARAMETER,
        // an `impl` block, which the protocol has no kind for
        K::Impl => SymbolKind::OBJECT,
    }
}

/// The places as the editor counts them, in the order given; `None` for one in a file that
/// has no text here. The lines of a file are found once for all the places in it: a
/// thousand uses in a long file are not a thousand passes over it.
fn locations<'p>(
    session: &mut Session<'_>,
    places: impl Iterator<Item = (&'p PathBuf, Span)>,
    utf8: bool,
) -> Vec<Option<Location>> {
    let places: Vec<(&PathBuf, Span)> = places.collect();
    // each file once: its address and text, then the starts of its lines
    let mut paths: Vec<&PathBuf> = Vec::new();
    let mut texts: Vec<Option<(Url, Arc<str>)>> = Vec::new();
    for (path, _) in &places {
        if !paths.contains(path) {
            paths.push(path);
            texts.push(
                session.source(path).and_then(|text| Some((Url::from_file_path(path).ok()?, text))),
            );
        }
    }
    let indexes: Vec<Option<LineIndex>> = texts
        .iter()
        .map(|file| file.as_ref().map(|(_, text)| LineIndex::new(text, utf8)))
        .collect();
    places
        .iter()
        .map(|(path, span)| {
            let file = paths.iter().position(|seen| seen == path)?;
            let (uri, _) = texts[file].as_ref()?;
            Some(Location { uri: uri.clone(), range: indexes[file].as_ref()?.range(*span) })
        })
        .collect()
}

/// The project's symbols whose names match the query.
#[allow(deprecated)] // `SymbolInformation::deprecated` has to be given a value
pub(super) async fn workspace_symbol(
    inner: &Arc<Inner>,
    params: WorkspaceSymbolParams,
) -> Option<Vec<SymbolInformation>> {
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let symbols = session.workspace_symbols(&params.query);
            let places = locations(
                session,
                symbols.iter().map(|symbol| (&symbol.location.path, symbol.location.span)),
                utf8,
            );
            let mut out = Vec::new();
            for (symbol, location) in symbols.into_iter().zip(places) {
                let Some(location) = location else { continue };
                out.push(SymbolInformation {
                    name: symbol.name,
                    kind: symbol_kind(symbol.kind),
                    tags: None,
                    deprecated: None,
                    location,
                    container_name: (!symbol.container.is_empty()).then_some(symbol.container),
                });
            }
            out
        })
        .await
}

/// The impls of a trait, the methods of a trait's method in them, the impls for a type.
pub(super) async fn implementation(
    inner: &Arc<Inner>,
    params: TextDocumentPositionParams,
) -> Option<Vec<Location>> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(params.position);
            let mut out = Vec::new();
            for found in session.implementations(&path, offset) {
                let Some(text) = session.source(&found.path) else { continue };
                let Ok(uri) = Url::from_file_path(&found.path) else { continue };
                out.push(Location { uri, range: LineIndex::new(&text, utf8).range(found.span) });
            }
            Some(out)
        })
        .await
        .flatten()
}

/// Every place in the file the symbol at the cursor is written.
pub(super) async fn document_highlight(
    inner: &Arc<Inner>,
    params: DocumentHighlightParams,
) -> Option<Vec<DocumentHighlight>> {
    let pos = params.text_document_position_params;
    let path = file_path(&pos.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let offset = index.offset(pos.position);
            Some(
                session
                    .highlights(&path, offset)
                    .into_iter()
                    .map(|(span, decl)| DocumentHighlight {
                        range: index.range(span),
                        kind: Some(if decl {
                            DocumentHighlightKind::WRITE
                        } else {
                            DocumentHighlightKind::READ
                        }),
                    })
                    .collect(),
            )
        })
        .await
        .flatten()
}

pub(super) async fn folding_range(
    inner: &Arc<Inner>,
    params: FoldingRangeParams,
) -> Option<Vec<FoldingRange>> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            Some(
                session
                    .folding_ranges(&path)
                    .into_iter()
                    .map(|(span, kind)| {
                        let range = index.range(span);
                        FoldingRange {
                            start_line: range.start.line,
                            start_character: None,
                            end_line: range.end.line,
                            end_character: None,
                            kind: match kind {
                                ebe_ide::FoldKind::Region => Some(FoldingRangeKind::Region),
                                ebe_ide::FoldKind::Imports => Some(FoldingRangeKind::Imports),
                                ebe_ide::FoldKind::Comment => Some(FoldingRangeKind::Comment),
                            },
                            collapsed_text: None,
                        }
                    })
                    .collect(),
            )
        })
        .await
        .flatten()
}

pub(super) async fn selection_range(
    inner: &Arc<Inner>,
    params: SelectionRangeParams,
) -> Option<Vec<SelectionRange>> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let offsets: Vec<u32> = params.positions.iter().map(|p| index.offset(*p)).collect();
            Some(
                session
                    .selection_ranges(&path, &offsets)
                    .into_iter()
                    .map(|spans| {
                        // the outermost first, each holding the one inside it
                        let mut parent: Option<Box<SelectionRange>> = None;
                        for span in spans.into_iter().rev() {
                            parent =
                                Some(Box::new(SelectionRange { range: index.range(span), parent }));
                        }
                        parent
                            .map(|b| *b)
                            .unwrap_or(SelectionRange { range: Range::default(), parent: None })
                    })
                    .collect(),
            )
        })
        .await
        .flatten()
}

#[allow(deprecated)] // `DocumentSymbol::deprecated` has to be given a value
fn outline(index: &LineIndex, symbol: ebe_ide::DocumentSymbol) -> DocumentSymbol {
    DocumentSymbol {
        name: symbol.name,
        detail: None,
        kind: symbol_kind(symbol.kind),
        tags: None,
        deprecated: None,
        range: index.range(symbol.span),
        selection_range: index.range(symbol.name_span),
        children: Some(symbol.children.into_iter().map(|c| outline(index, c)).collect()),
    }
}

pub(super) async fn document_symbol(
    inner: &Arc<Inner>,
    params: DocumentSymbolParams,
) -> Option<DocumentSymbolResponse> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let symbols =
                session.document_symbols(&path).into_iter().map(|s| outline(&index, s)).collect();
            Some(DocumentSymbolResponse::Nested(symbols))
        })
        .await
        .flatten()
}

pub(super) async fn references(
    inner: &Arc<Inner>,
    params: ReferenceParams,
) -> Option<Vec<Location>> {
    let pos = params.text_document_position;
    let path = file_path(&pos.text_document.uri)?;
    let with_declaration = params.context.include_declaration;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let found = session.references(&path, offset, with_declaration);
            Some(
                locations(session, found.iter().map(|found| (&found.path, found.span)), utf8)
                    .into_iter()
                    .flatten()
                    .collect(),
            )
        })
        .await
        .flatten()
}

pub(super) async fn rename(
    inner: &Arc<Inner>,
    params: RenameParams,
) -> Result<Option<WorkspaceEdit>> {
    let pos = params.text_document_position;
    let Some(path) = file_path(&pos.text_document.uri) else { return Ok(None) };
    let new_name = params.new_name;
    let utf8 = inner.utf8();
    let snapshot = inner.snapshot();
    let result = inner
        .query_with(snapshot.clone(), move |session| -> std::result::Result<_, String> {
            let text = session.source(&path).ok_or("this file is not open")?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let mut changes = Vec::new();
            for (file, edits) in session.rename(&path, offset, &new_name)? {
                changes.push(
                    DocumentEdits::new(session, file, edits, utf8).ok_or("a file disappeared")?,
                );
            }
            Ok((EditSource::new(path, text), changes))
        })
        .await;
    match result {
        Some(Ok((source, changes))) => {
            check_edit_sources(
                inner,
                &snapshot,
                std::iter::once(&source).chain(changes.iter().map(|edit| &edit.source)),
            )
            .await?;
            Ok(Some(workspace_edit(
                &snapshot,
                inner.document_changes.load(Ordering::SeqCst),
                changes,
            )))
        }
        Some(Err(message)) => Err(Error::invalid_params(message)),
        None => Ok(None),
    }
}

pub(super) async fn prepare_rename(
    inner: &Arc<Inner>,
    params: TextDocumentPositionParams,
) -> Option<PrepareRenameResponse> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let span = session.prepare_rename(&path, index.offset(params.position))?;
            Some(PrepareRenameResponse::Range(index.range(span)))
        })
        .await
        .flatten()
}

pub(super) async fn type_definition(
    inner: &Arc<Inner>,
    params: TextDocumentPositionParams,
) -> Option<Location> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(params.position);
            let target = session.type_definition(&path, offset)?;
            let text = session.source(&target.path)?;
            Some(Location {
                uri: Url::from_file_path(target.path).ok()?,
                range: LineIndex::new(&text, utf8).range(target.span),
            })
        })
        .await
        .flatten()
}

pub(super) async fn formatting(
    inner: &Arc<Inner>,
    params: DocumentFormattingParams,
) -> Result<Option<Vec<TextEdit>>> {
    let Some(path) = file_path(&params.text_document.uri) else { return Ok(None) };
    let utf8 = inner.utf8();
    let snapshot = inner.snapshot();
    let result = inner
        .query_with(snapshot.clone(), move |session| {
            let text = session.source(&path)?;
            let formatted = session.format(&path)?;
            let edits = if formatted == *text {
                Vec::new()
            } else {
                let index = LineIndex::new(&text, utf8);
                vec![TextEdit { range: index.range((0, text.len() as u32)), new_text: formatted }]
            };
            Some((EditSource::new(path, text), edits))
        })
        .await
        .flatten();
    let Some((source, edits)) = result else { return Ok(None) };
    check_edit_sources(inner, &snapshot, std::iter::once(&source)).await?;
    Ok(Some(edits))
}

/// The types of variables and the names of parameters in the range asked about.
pub(super) async fn inlay_hint(
    inner: &Arc<Inner>,
    params: InlayHintParams,
) -> Result<Option<Vec<InlayHint>>> {
    let Some(path) = file_path(&params.text_document.uri) else { return Ok(None) };
    let utf8 = inner.utf8();
    let range = params.range;
    let hints = inner
        .query(move |session| {
            let text = session.source(&path).unwrap_or_default();
            let index = LineIndex::new(&text, utf8);
            let span = (index.offset(range.start), index.offset(range.end));
            session
                .inlay_hints(&path, span)
                .into_iter()
                .map(|h| {
                    let parameter = h.kind == ebe_ide::InlayKind::Parameter;
                    InlayHint {
                        position: index.range((h.offset, h.offset)).start,
                        label: InlayHintLabel::String(h.label),
                        kind: Some(if parameter {
                            InlayHintKind::PARAMETER
                        } else {
                            InlayHintKind::TYPE
                        }),
                        text_edits: None,
                        tooltip: None,
                        padding_left: None,
                        padding_right: Some(parameter),
                        data: None,
                    }
                })
                .collect::<Vec<_>>()
        })
        .await;
    Ok(hints)
}

/// The quick fixes the engine has for the diagnostics in the range asked about.
pub(super) async fn code_action(
    inner: &Arc<Inner>,
    params: CodeActionParams,
) -> Result<Option<CodeActionResponse>> {
    let Some(path) = file_path(&params.text_document.uri) else { return Ok(None) };
    let utf8 = inner.utf8();
    let snapshot = inner.snapshot();
    let range = params.range;
    let requested = |kind: &CodeActionKind, by_default| {
        params.context.only.as_ref().map_or(by_default, |only| {
            only.iter().any(|parent| {
                kind == parent
                    || parent.as_str().is_empty()
                    || kind
                        .as_str()
                        .strip_prefix(parent.as_str())
                        .is_some_and(|tail| tail.starts_with('.'))
            })
        })
    };
    let quick_fixes = requested(&CodeActionKind::QUICKFIX, true);
    let refactors = requested(&CodeActionKind::REFACTOR_REWRITE, true);
    let organize = requested(&CodeActionKind::SOURCE_ORGANIZE_IMPORTS, false);
    let fixes = inner
        .query_with(snapshot.clone(), move |session| {
            let text = session.source(&path).unwrap_or_default();
            // a manifest is no source of the program: the places of its problems, which a
            // fix is asked for at, are places in the file on disk
            let on_disk = session
                .source(&path)
                .is_none()
                .then(|| std::fs::read_to_string(&path).ok())
                .flatten();
            let index = LineIndex::new(on_disk.as_deref().unwrap_or(&text), utf8);
            let span = (index.offset(range.start), index.offset(range.end));
            let mut fixes: Vec<_> = if quick_fixes || refactors {
                session
                    .code_actions(&path, span)
                    .into_iter()
                    .filter(|fix| if fix.refactor { refactors } else { quick_fixes })
                    .map(|fix| {
                        (
                            if fix.refactor {
                                CodeActionKind::REFACTOR_REWRITE
                            } else {
                                CodeActionKind::QUICKFIX
                            },
                            fix,
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if organize
                && let Some(edits) = session.organize_imports(&path)
                && !edits.is_empty()
            {
                fixes.push((
                    CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
                    Fix {
                        title: "Organize imports".to_string(),
                        edits: vec![(path.clone(), edits)],
                        preferred: false,
                        diagnostic: None,
                        command: None,
                        refactor: false,
                    },
                ));
            }
            // the ranges of the edits, as the editor counts
            let mut out = Vec::new();
            for (kind, fix) in fixes {
                let Some(changes) = fix
                    .edits
                    .iter()
                    .map(|(file, edits)| {
                        DocumentEdits::new(session, file.clone(), edits.clone(), utf8)
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                let diagnostic = fix
                    .diagnostic
                    .as_ref()
                    .map(|(span, message)| (index.range(*span), message.clone()));
                out.push((kind, fix, changes, diagnostic));
            }
            (EditSource::new(path, text), out)
        })
        .await;
    let Some((source, fixes)) = fixes else { return Ok(None) };
    let targets: Vec<_> = fixes
        .iter()
        .flat_map(|(_, _, changes, _)| changes.iter().map(|edit| &edit.source))
        .collect();
    let edit_sources_current = targets.is_empty()
        || check_edit_sources(inner, &snapshot, std::iter::once(&source).chain(targets))
            .await
            .is_ok();
    let mut actions = Vec::new();
    for (kind, fix, changes, diagnostic) in fixes {
        let edit = if changes.is_empty() {
            None
        } else {
            if !edit_sources_current {
                continue;
            }
            Some(workspace_edit(&snapshot, inner.document_changes.load(Ordering::SeqCst), changes))
        };
        let diagnostics = diagnostic.map(|(range, message)| {
            vec![Diagnostic {
                range,
                message,
                source: Some("ebe".to_string()),
                ..Diagnostic::default()
            }]
        });
        // the fetch is run by this server; an editor that has a server for each project
        // takes it as a command of its own, with the project it is for
        let command = fix.command.map(|name| {
            if name == super::FETCH && inner.client_runs(super::CLIENT_FETCH) {
                let root = inner.shared.engine.root().to_string_lossy().into_owned();
                Command {
                    title: fix.title.clone(),
                    command: super::CLIENT_FETCH.to_string(),
                    arguments: Some(vec![serde_json::json!(root)]),
                }
            } else {
                Command { title: fix.title.clone(), command: name, arguments: None }
            }
        });
        actions.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: fix.title,
            kind: Some(kind),
            diagnostics,
            edit,
            command,
            is_preferred: fix.preferred.then_some(true),
            ..CodeAction::default()
        }));
    }
    Ok(Some(actions))
}

#[derive(Clone)]
struct EditSource {
    path: PathBuf,
    text: Arc<str>,
}

impl EditSource {
    fn new(path: PathBuf, text: Arc<str>) -> Self {
        Self { path: dunce::canonicalize(&path).unwrap_or(path), text }
    }

    fn matches_disk(&self) -> bool {
        std::fs::read_to_string(&self.path).is_ok_and(|text| text == *self.text)
    }
}

struct DocumentEdits {
    source: EditSource,
    uri: Url,
    edits: Vec<TextEdit>,
}

impl DocumentEdits {
    fn new(
        session: &mut Session<'_>,
        file: PathBuf,
        replacements: Vec<(Span, String)>,
        utf8: bool,
    ) -> Option<Self> {
        let text = session.source(&file)?;
        let index = LineIndex::new(&text, utf8);
        let edits = replacements
            .into_iter()
            .map(|(span, new_text)| TextEdit { range: index.range(span), new_text })
            .collect();
        let uri = Url::from_file_path(&file).ok()?;
        Some(Self { source: EditSource::new(file, text), uri, edits })
    }
}

async fn check_edit_sources<'a>(
    inner: &Inner,
    snapshot: &OpenBuffers,
    sources: impl IntoIterator<Item = &'a EditSource>,
) -> Result<()> {
    let mut paths = Vec::new();
    let mut closed = HashMap::new();
    for source in sources {
        paths.push(&source.path);
        if snapshot.version(&source.path).is_none() {
            closed.entry(&source.path).or_insert(source);
        }
    }
    if !closed.is_empty() {
        let closed: Vec<_> = closed.into_values().cloned().collect();
        if !tokio::task::spawn_blocking(move || closed.iter().all(EditSource::matches_disk))
            .await
            .unwrap_or(false)
        {
            return Err(Error::content_modified());
        }
    }
    let current = inner.snapshot();
    check_open_sources(snapshot, &current, paths)
}

fn check_open_sources<'a>(
    snapshot: &OpenBuffers,
    current: &OpenBuffers,
    paths: impl IntoIterator<Item = &'a PathBuf>,
) -> Result<()> {
    if paths.into_iter().any(|path| !snapshot.same_document(current, path)) {
        return Err(Error::content_modified());
    }
    Ok(())
}

fn workspace_edit(
    snapshot: &OpenBuffers,
    document_changes: bool,
    changes: Vec<DocumentEdits>,
) -> WorkspaceEdit {
    if document_changes {
        let edits = changes
            .into_iter()
            .map(|DocumentEdits { source, uri, edits }| TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri,
                    version: snapshot.version(&source.path),
                },
                edits: edits.into_iter().map(OneOf::Left).collect(),
            })
            .collect();
        WorkspaceEdit {
            document_changes: Some(DocumentChanges::Edits(edits)),
            ..WorkspaceEdit::default()
        }
    } else {
        let changes = changes.into_iter().map(|edit| (edit.uri, edit.edits)).collect();
        WorkspaceEdit { changes: Some(changes), ..WorkspaceEdit::default() }
    }
}

// --- Call Hierarchy, Type Hierarchy, and `ebe/slice` ----------------------------------------

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EbeSliceParams {
    pub text_document: TextDocumentIdentifier,
    pub position: Position,
    #[serde(default)]
    pub direction: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EbeSliceResponse {
    pub symbol_id: String,
    pub target_name: String,
    pub direction: String,
    pub function_range: Range,
    pub focus_ranges: Vec<Range>,
    pub move_ranges: Vec<Range>,
    pub drop_ranges: Vec<Range>,
}

fn lsp_symbol_kind(kind: ebe_inspect_model::SymbolKind) -> SymbolKind {
    match kind {
        ebe_inspect_model::SymbolKind::Fn | ebe_inspect_model::SymbolKind::ExternFn => {
            SymbolKind::FUNCTION
        }
        ebe_inspect_model::SymbolKind::Method => SymbolKind::METHOD,
        ebe_inspect_model::SymbolKind::Struct => SymbolKind::STRUCT,
        ebe_inspect_model::SymbolKind::Enum => SymbolKind::ENUM,
        ebe_inspect_model::SymbolKind::Trait => SymbolKind::INTERFACE,
        ebe_inspect_model::SymbolKind::Const => SymbolKind::CONSTANT,
        ebe_inspect_model::SymbolKind::Static => SymbolKind::VARIABLE,
        ebe_inspect_model::SymbolKind::TypeAlias => SymbolKind::TYPE_PARAMETER,
    }
}

fn symbol_range(
    session: &mut Session<'_>,
    sym: &ebe_inspect_model::SymbolNode,
    utf8: bool,
) -> Option<(Url, Range)> {
    let abs = session.absolute(&sym.file);
    let uri = Url::from_file_path(&abs).ok()?;
    let text = session.text(&sym.file).map(|(t, _)| t)?;
    let index = LineIndex::new(&text, utf8);
    let range = if sym.span.1 > sym.span.0 {
        index.range(sym.span)
    } else {
        let l = sym.start_line.saturating_sub(1);
        Range::new(Position::new(l, 0), Position::new(l, 0))
    };
    Some((uri, range))
}

fn call_item(
    session: &mut Session<'_>,
    sym: &ebe_inspect_model::SymbolNode,
    utf8: bool,
) -> Option<CallHierarchyItem> {
    let (uri, range) = symbol_range(session, sym, utf8)?;
    let selection_range = session
        .text(&sym.file)
        .map_or(range, |(text, _)| LineIndex::new(&text, utf8).range(sym.identifier_span));
    Some(CallHierarchyItem {
        name: sym.qualified.clone(),
        kind: lsp_symbol_kind(sym.kind),
        tags: None,
        detail: Some(sym.signature.clone()),
        uri,
        range,
        selection_range,
        data: Some(serde_json::json!({ "symbolId": sym.id })),
    })
}

fn type_item(
    session: &mut Session<'_>,
    sym: &ebe_inspect_model::SymbolNode,
    utf8: bool,
) -> Option<TypeHierarchyItem> {
    let (uri, range) = symbol_range(session, sym, utf8)?;
    Some(TypeHierarchyItem {
        name: sym.qualified.clone(),
        kind: lsp_symbol_kind(sym.kind),
        tags: None,
        detail: Some(sym.signature.clone()),
        uri,
        range,
        selection_range: range,
        data: Some(serde_json::json!({ "symbolId": sym.id })),
    })
}

fn find_symbol_at_cursor<'a>(
    session: &mut Session<'_>,
    graph: &'a ebe_inspect_model::WorkspaceGraph,
    path: &std::path::Path,
    offset: u32,
    want_fn: bool,
) -> Option<&'a ebe_inspect_model::SymbolNode> {
    // First try go-to-definition so calling Call/Type Hierarchy on a call site or type ref works!
    let (target_path, target_offset) = match session.definition(path, offset) {
        Some(loc) => (loc.path, loc.span.0),
        None => (path.to_path_buf(), offset),
    };
    let logical = session.logical(&target_path)?;
    let matches_kind = |k: ebe_inspect_model::SymbolKind| {
        if want_fn {
            matches!(
                k,
                ebe_inspect_model::SymbolKind::Fn
                    | ebe_inspect_model::SymbolKind::Method
                    | ebe_inspect_model::SymbolKind::ExternFn
            )
        } else {
            matches!(
                k,
                ebe_inspect_model::SymbolKind::Struct
                    | ebe_inspect_model::SymbolKind::Enum
                    | ebe_inspect_model::SymbolKind::Trait
            )
        }
    };
    // Direct span hit
    if let Some(sym) = graph
        .symbols
        .iter()
        .filter(|s| {
            s.file == logical
                && matches_kind(s.kind)
                && s.span.0 <= target_offset
                && target_offset <= s.span.1
        })
        .min_by_key(|s| s.span.1.saturating_sub(s.span.0))
    {
        return Some(sym);
    }
    // Fallback: line match
    let text = session.text(&logical).map(|(t, _)| t)?;
    let line = LineIndex::new(&text, true).position(target_offset).line + 1;
    graph
        .symbols
        .iter()
        .filter(|s| {
            s.file == logical && matches_kind(s.kind) && s.start_line <= line && line <= s.end_line
        })
        .min_by_key(|s| s.end_line.saturating_sub(s.start_line))
}

/// Whether an edge of the inspector's graph is shown in the call hierarchy: a call that is
/// written, also one through a type parameter or a `dyn` value, which ends at the method
/// the trait declares, and from there the methods of the impls, which such a call may run.
/// What the graph has besides is no call and is left out, as the protocol has no way to
/// say what else it is: a destructor that runs when a value is dropped, a function passed
/// as a value, a static that is used.
fn in_call_hierarchy(kind: ebe_inspect_model::CallKind) -> bool {
    use ebe_inspect_model::CallKind as K;
    match kind {
        K::Direct | K::TraitDispatch | K::DynDispatch | K::ExternC | K::TraitImpl => true,
        K::ClosureOrDyn | K::DerivedGlue | K::ImplicitDrop | K::FnValue | K::StaticUse => false,
    }
}

/// Where in the calling function an edge is: the call, or for the step from a trait's
/// method to the method of an impl, which is written nowhere, the name of the trait's
/// method (the place the edge itself has is the impl's method, in another file).
fn call_site(
    edge: &ebe_inspect_model::CallEdge,
    from: Option<&ebe_inspect_model::SymbolNode>,
) -> (u32, u32) {
    match (edge.kind, from) {
        (ebe_inspect_model::CallKind::TraitImpl, Some(from)) => from.identifier_span,
        _ => edge.span,
    }
}

pub(super) async fn prepare_call_hierarchy(
    inner: &Arc<Inner>,
    params: CallHierarchyPrepareParams,
) -> Option<Vec<CallHierarchyItem>> {
    let pos = params.text_document_position_params;
    let path = file_path(&pos.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query_named("prepareCallHierarchy", inner.snapshot(), move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let graph =
                session.inspect_graph(ebe_inspect_model::InspectScope::WithDependencies, false);
            let sym = find_symbol_at_cursor(session, &graph, &path, offset, true)?;
            call_item(session, sym, utf8).map(|item| vec![item])
        })
        .await
        .flatten()
}

pub(super) async fn incoming_calls(
    inner: &Arc<Inner>,
    params: CallHierarchyIncomingCallsParams,
) -> Option<Vec<CallHierarchyIncomingCall>> {
    let target_id = params
        .item
        .data
        .as_ref()
        .and_then(|d| d.get("symbolId"))
        .and_then(|v| v.as_str())?
        .to_string();
    let utf8 = inner.utf8();
    inner
        .query_named("incomingCalls", inner.snapshot(), move |session| {
            let graph =
                session.inspect_graph(ebe_inspect_model::InspectScope::WithDependencies, false);
            let sym_map: HashMap<&str, &ebe_inspect_model::SymbolNode> =
                graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
            let mut by_caller: HashMap<&str, Vec<(u32, u32)>> = HashMap::new();
            for edge in &graph.call_edges {
                if edge.to == target_id && in_call_hierarchy(edge.kind) {
                    let site = call_site(edge, sym_map.get(edge.from.as_str()).copied());
                    by_caller.entry(edge.from.as_str()).or_default().push(site);
                }
            }
            let mut out = Vec::new();
            for (caller_id, lines) in by_caller {
                let Some(&caller_sym) = sym_map.get(caller_id) else { continue };
                let Some(from) = call_item(session, caller_sym, utf8) else { continue };
                let Some((text, _)) = session.text(&caller_sym.file) else { continue };
                let index = LineIndex::new(&text, utf8);
                let from_ranges = lines.into_iter().map(|span| index.range(span)).collect();
                out.push(CallHierarchyIncomingCall { from, from_ranges });
            }
            out.sort_by(|a, b| a.from.name.cmp(&b.from.name));
            Some(out)
        })
        .await
        .flatten()
}

pub(super) async fn outgoing_calls(
    inner: &Arc<Inner>,
    params: CallHierarchyOutgoingCallsParams,
) -> Option<Vec<CallHierarchyOutgoingCall>> {
    let source_id = params
        .item
        .data
        .as_ref()
        .and_then(|d| d.get("symbolId"))
        .and_then(|v| v.as_str())?
        .to_string();
    let utf8 = inner.utf8();
    inner
        .query_named("outgoingCalls", inner.snapshot(), move |session| {
            let graph =
                session.inspect_graph(ebe_inspect_model::InspectScope::WithDependencies, false);
            let sym_map: HashMap<&str, &ebe_inspect_model::SymbolNode> =
                graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
            let mut by_callee: HashMap<&str, Vec<(u32, u32)>> = HashMap::new();
            let source = sym_map.get(source_id.as_str()).copied();
            for edge in &graph.call_edges {
                if edge.from == source_id && in_call_hierarchy(edge.kind) {
                    by_callee.entry(edge.to.as_str()).or_default().push(call_site(edge, source));
                }
            }
            let mut out = Vec::new();
            let (text, _) = session.text(&sym_map.get(source_id.as_str())?.file)?;
            let index = LineIndex::new(&text, utf8);
            for (callee_id, lines) in by_callee {
                let Some(&callee_sym) = sym_map.get(callee_id) else { continue };
                let Some(to) = call_item(session, callee_sym, utf8) else { continue };
                let from_ranges = lines.into_iter().map(|span| index.range(span)).collect();
                out.push(CallHierarchyOutgoingCall { to, from_ranges });
            }
            out.sort_by(|a, b| a.to.name.cmp(&b.to.name));
            Some(out)
        })
        .await
        .flatten()
}

pub(super) async fn prepare_type_hierarchy(
    inner: &Arc<Inner>,
    params: TypeHierarchyPrepareParams,
) -> Option<Vec<TypeHierarchyItem>> {
    let pos = params.text_document_position_params;
    let path = file_path(&pos.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query_named("prepareTypeHierarchy", inner.snapshot(), move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let graph =
                session.inspect_graph(ebe_inspect_model::InspectScope::WithDependencies, false);
            let sym = find_symbol_at_cursor(session, &graph, &path, offset, false)?;
            type_item(session, sym, utf8).map(|item| vec![item])
        })
        .await
        .flatten()
}

pub(super) async fn supertypes(
    inner: &Arc<Inner>,
    params: TypeHierarchySupertypesParams,
) -> Option<Vec<TypeHierarchyItem>> {
    let id = params
        .item
        .data
        .as_ref()
        .and_then(|d| d.get("symbolId"))
        .and_then(|v| v.as_str())?
        .to_string();
    let utf8 = inner.utf8();
    inner
        .query_named("supertypes", inner.snapshot(), move |session| {
            let graph =
                session.inspect_graph(ebe_inspect_model::InspectScope::WithDependencies, false);
            let sym_map: HashMap<&str, &ebe_inspect_model::SymbolNode> =
                graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
            let mut out = Vec::new();
            for edge in &graph.type_edges {
                if edge.from == id
                    && edge.kind == ebe_inspect_model::TypeEdgeKind::TraitImpl
                    && let Some(&tr) = sym_map.get(edge.to.as_str())
                    && let Some(item) = type_item(session, tr, utf8)
                {
                    out.push(item);
                }
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            out.dedup_by(|a, b| a.name == b.name);
            Some(out)
        })
        .await
        .flatten()
}

pub(super) async fn subtypes(
    inner: &Arc<Inner>,
    params: TypeHierarchySubtypesParams,
) -> Option<Vec<TypeHierarchyItem>> {
    let id = params
        .item
        .data
        .as_ref()
        .and_then(|d| d.get("symbolId"))
        .and_then(|v| v.as_str())?
        .to_string();
    let utf8 = inner.utf8();
    inner
        .query_named("subtypes", inner.snapshot(), move |session| {
            let graph =
                session.inspect_graph(ebe_inspect_model::InspectScope::WithDependencies, false);
            let sym_map: HashMap<&str, &ebe_inspect_model::SymbolNode> =
                graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
            let mut out = Vec::new();
            for edge in &graph.type_edges {
                if edge.to == id
                    && edge.kind == ebe_inspect_model::TypeEdgeKind::TraitImpl
                    && let Some(&adt) = sym_map.get(edge.from.as_str())
                    && let Some(item) = type_item(session, adt, utf8)
                {
                    out.push(item);
                }
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            out.dedup_by(|a, b| a.name == b.name);
            Some(out)
        })
        .await
        .flatten()
}

pub(super) async fn ebe_slice(
    inner: &Arc<Inner>,
    params: EbeSliceParams,
) -> Option<EbeSliceResponse> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    let dir = match params.direction.as_deref().unwrap_or("both") {
        "backward" => ebe_inspect_model::SliceDirection::Backward,
        "forward" => ebe_inspect_model::SliceDirection::Forward,
        _ => ebe_inspect_model::SliceDirection::Both,
    };
    let snapshot = inner.snapshot();
    let request_path = path.clone();
    let result = inner
        .query_named("ebe/slice", snapshot.clone(), move |session| {
            let text = session.source(&request_path)?;
            let index = LineIndex::new(&text, utf8);
            let offset = index.offset(params.position);
            let logical = session.logical(&request_path)?;
            let slice = session.inspect_slice(&logical, offset, dir).ok()?;
            let to_ranges = |spans: &[ebe_inspect_model::SourceSpan]| -> Vec<Range> {
                spans.iter().map(|s| index.range((s.start_byte, s.end_byte))).collect()
            };
            let checked = session.checked(&logical)?;
            let fn_span = checked
                .0
                .mir
                .iter()
                .filter(|b| b.span.0 <= offset && offset < b.span.1)
                .min_by_key(|b| b.span.1 - b.span.0)
                .map_or((0, 0), |b| b.span);
            Some(EbeSliceResponse {
                symbol_id: slice.symbol_id,
                target_name: slice.target_name,
                direction: match slice.direction {
                    ebe_inspect_model::SliceDirection::Backward => "backward".to_string(),
                    ebe_inspect_model::SliceDirection::Forward => "forward".to_string(),
                    ebe_inspect_model::SliceDirection::Both => "both".to_string(),
                },
                function_range: index.range(fn_span),
                focus_ranges: to_ranges(&slice.focus_spans),
                move_ranges: to_ranges(&slice.move_spans),
                drop_ranges: to_ranges(&slice.drop_spans),
            })
        })
        .await
        .flatten();
    if snapshot.same_document(&inner.snapshot(), &path) { result } else { None }
}

/// `ebe/typeLayout`: how the type at a place lies in memory, for an editor to draw. The
/// place is a type's name, or anything that has a type: a variable, a field, an expression.
/// The answer is what `ebe inspect layout --format json` gives for one type, with the same
/// names, so one description serves the editor, the command line and the MCP tool.
pub(super) async fn ebe_type_layout(
    inner: &Arc<Inner>,
    params: TextDocumentPositionParams,
) -> Option<ebe_inspect_model::TypeLayout> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    let snapshot = inner.snapshot();
    let request_path = path.clone();
    let result = inner
        .query_named("ebe/typeLayout", snapshot.clone(), move |session| {
            let text = session.source(&request_path)?;
            let offset = LineIndex::new(&text, utf8).offset(params.position);
            let logical = session.logical(&request_path)?;
            session.layout_at(&logical, offset)
        })
        .await
        .flatten();
    if snapshot.same_document(&inner.snapshot(), &path) { result } else { None }
}

#[cfg(test)]
mod tests {
    use super::super::OpenBuffers;
    use super::*;

    #[test]
    fn rename_rejects_an_affected_buffer_that_changed_after_analysis() {
        // absolute paths, which a `file:` address needs
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let source = PathBuf::from(format!("{root}source.ebe"));
        let affected = PathBuf::from(format!("{root}other.ebe"));
        let mut before = OpenBuffers::default();
        before.text.insert(affected.clone(), Arc::from("original text"));
        before.versions.insert(affected.clone(), 1);
        let mut after = before.clone();
        assert!(check_open_sources(&before, &after, [&source, &affected]).is_ok());
        // A reopened buffer can reuse the same version, even when its text differs.
        after.text.insert(affected.clone(), Arc::from("new text"));
        assert_eq!(
            check_open_sources(&before, &after, [&source, &affected]).unwrap_err().code,
            Error::content_modified().code,
        );
    }

    #[test]
    fn closed_edit_source_must_still_match_disk() {
        let path = std::env::temp_dir().join(format!("ebe-lsp-edit-source-{}", std::process::id()));
        std::fs::write(&path, "original text").unwrap();
        let source = EditSource::new(path.clone(), Arc::from("original text"));
        let original_matches = source.matches_disk();
        std::fs::write(&path, "updated text").unwrap();
        let updated_matches = source.matches_disk();
        std::fs::remove_file(path).unwrap();
        assert!(original_matches);
        assert!(!updated_matches);
        assert!(!source.matches_disk());
    }
}
