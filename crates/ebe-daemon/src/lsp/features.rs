//! Requests an editor makes while code is being written: completion, signature help,
//! the outline of a file, references and rename. Each is one engine query, with offsets
//! turned into the editor's positions and back.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use ebe_ide::{CompletionKind, IdeSession};
use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::*;

use super::{Inner, LineIndex, file_path};

pub(super) async fn completion(
    inner: &Arc<Inner>,
    params: CompletionParams,
) -> Option<CompletionResponse> {
    let pos = params.text_document_position;
    let path = file_path(&pos.text_document.uri)?;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let items = session
                .completions(&path, offset)
                .into_iter()
                .map(|c| CompletionItem {
                    label: c.label,
                    kind: Some(match c.kind {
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
                    }),
                    detail: c.detail,
                    ..CompletionItem::default()
                })
                .collect();
            Some(CompletionResponse::Array(items))
        })
        .await
        .flatten()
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

/// "Run test" and "Debug" above each `#[test]` function: commands for the editor, with the
/// project's root and the test's name, as `ebe test --exact` takes it.
pub(super) async fn code_lens(inner: &Arc<Inner>, params: CodeLensParams) -> Option<Vec<CodeLens>> {
    let path = file_path(&params.text_document.uri)?;
    let utf8 = inner.utf8();
    let root = inner.shared.engine.root().to_string_lossy().into_owned();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let index = LineIndex::new(&text, utf8);
            let mut out = Vec::new();
            for test in session.tests_in(&path) {
                let range = index.range(test.span);
                let args = Some(vec![serde_json::json!(root), serde_json::json!(test.name)]);
                let run = if test.ignored { "$(play) Run ignored test" } else { "$(play) Run test" };
                out.push(CodeLens {
                    range,
                    command: Some(Command { title: run.to_string(), command: "ebe.runTest".to_string(), arguments: args.clone() }),
                    data: None,
                });
                out.push(CodeLens {
                    range,
                    command: Some(Command { title: "$(debug-alt) Debug".to_string(), command: "ebe.debugTest".to_string(), arguments: args }),
                    data: None,
                });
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
    }
}

/// The project's symbols whose names match the query.
#[allow(deprecated)] // `SymbolInformation::deprecated` has to be given a value
pub(super) async fn workspace_symbol(inner: &Arc<Inner>, params: WorkspaceSymbolParams) -> Option<Vec<SymbolInformation>> {
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let mut out = Vec::new();
            for symbol in session.workspace_symbols(&params.query) {
                let Some(text) = session.source(&symbol.location.path) else { continue };
                let Ok(uri) = Url::from_file_path(&symbol.location.path) else { continue };
                out.push(SymbolInformation {
                    name: symbol.name,
                    kind: symbol_kind(symbol.kind),
                    tags: None,
                    deprecated: None,
                    location: Location { uri, range: LineIndex::new(&text, utf8).range(symbol.location.span) },
                    container_name: (!symbol.container.is_empty()).then_some(symbol.container),
                });
            }
            out
        })
        .await
}

/// The impls of a trait, the methods of a trait's method in them, the impls for a type.
pub(super) async fn implementation(inner: &Arc<Inner>, params: TextDocumentPositionParams) -> Option<Vec<Location>> {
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
pub(super) async fn document_highlight(inner: &Arc<Inner>, params: DocumentHighlightParams) -> Option<Vec<DocumentHighlight>> {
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
                        kind: Some(if decl { DocumentHighlightKind::WRITE } else { DocumentHighlightKind::READ }),
                    })
                    .collect(),
            )
        })
        .await
        .flatten()
}

pub(super) async fn folding_range(inner: &Arc<Inner>, params: FoldingRangeParams) -> Option<Vec<FoldingRange>> {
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

pub(super) async fn selection_range(inner: &Arc<Inner>, params: SelectionRangeParams) -> Option<Vec<SelectionRange>> {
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
                            parent = Some(Box::new(SelectionRange { range: index.range(span), parent }));
                        }
                        parent.map(|b| *b).unwrap_or(SelectionRange { range: Range::default(), parent: None })
                    })
                    .collect(),
            )
        })
        .await
        .flatten()
}

#[allow(deprecated)] // `DocumentSymbol::deprecated` has to be given a value
fn outline(index: &LineIndex, symbol: ebe_ide::DocumentSymbol) -> DocumentSymbol {
    use ebe_ide::SymbolKind as K;
    DocumentSymbol {
        name: symbol.name,
        detail: None,
        kind: match symbol.kind {
            K::Function => SymbolKind::FUNCTION,
            K::Method => SymbolKind::METHOD,
            K::Struct => SymbolKind::STRUCT,
            K::Enum => SymbolKind::ENUM,
            K::EnumMember => SymbolKind::ENUM_MEMBER,
            K::Field => SymbolKind::FIELD,
            K::Constant => SymbolKind::CONSTANT,
            K::Trait => SymbolKind::INTERFACE,
        },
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

pub(super) async fn references(inner: &Arc<Inner>, params: ReferenceParams) -> Option<Vec<Location>> {
    let pos = params.text_document_position;
    let path = file_path(&pos.text_document.uri)?;
    let with_declaration = params.context.include_declaration;
    let utf8 = inner.utf8();
    inner
        .query(move |session| {
            let text = session.source(&path)?;
            let offset = LineIndex::new(&text, utf8).offset(pos.position);
            let mut out = Vec::new();
            for found in session.references(&path, offset, with_declaration) {
                let Some(text) = session.source(&found.path) else { continue };
                let Ok(uri) = Url::from_file_path(&found.path) else { continue };
                out.push(Location { uri, range: LineIndex::new(&text, utf8).range(found.span) });
            }
            Some(out)
        })
        .await
        .flatten()
}

pub(super) async fn rename(inner: &Arc<Inner>, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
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
                let text = session.source(&file).ok_or("a file disappeared")?;
                let index = LineIndex::new(&text, utf8);
                let uri = Url::from_file_path(&file).map_err(|_| "a path cannot be shown")?;
                changes.push((
                    file, uri,
                    edits
                        .into_iter()
                        .map(|(span, new_text)| TextEdit { range: index.range(span), new_text })
                        .collect::<Vec<_>>(),
                ));
            }
            Ok((path, changes))
        })
        .await;
    match result {
        Some(Ok((path, changes))) => {
            let path = dunce::canonicalize(&path).unwrap_or(path);
            rename_edit(&snapshot, &inner.snapshot(), &path, inner.document_changes.load(Ordering::SeqCst), changes)
                .map(Some)
        }
        Some(Err(message)) => Err(Error::invalid_params(message)),
        None => Ok(None),
    }
}

/// The types of variables and the names of parameters in the range asked about.
pub(super) async fn inlay_hint(inner: &Arc<Inner>, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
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
                        kind: Some(if parameter { InlayHintKind::PARAMETER } else { InlayHintKind::TYPE }),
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
pub(super) async fn code_action(inner: &Arc<Inner>, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
    let Some(path) = file_path(&params.text_document.uri) else { return Ok(None) };
    let utf8 = inner.utf8();
    let snapshot = inner.snapshot();
    let range = params.range;
    let fixes = inner
        .query_with(snapshot.clone(), move |session| {
            let text = session.source(&path).unwrap_or_default();
            let index = LineIndex::new(&text, utf8);
            let span = (index.offset(range.start), index.offset(range.end));
            let fixes = session.code_actions(&path, span);
            // the ranges of the edits, as the editor counts
            let mut out = Vec::new();
            for fix in fixes {
                let mut changes = Vec::new();
                for (file, edits) in &fix.edits {
                    let text = session.source(file).unwrap_or_default();
                    let index = LineIndex::new(&text, utf8);
                    let Ok(uri) = Url::from_file_path(file) else { continue };
                    let edits = edits.iter().map(|(span, new_text)| TextEdit { range: index.range(*span), new_text: new_text.clone() }).collect::<Vec<_>>();
                    changes.push((file.clone(), uri, edits));
                }
                let diagnostic = fix.diagnostic.as_ref().map(|(span, message)| (index.range(*span), message.clone()));
                out.push((fix, changes, diagnostic));
            }
            (path, out)
        })
        .await;
    let Some((path, fixes)) = fixes else { return Ok(None) };
    let path = dunce::canonicalize(&path).unwrap_or(path);
    let mut actions = Vec::new();
    for (fix, changes, diagnostic) in fixes {
        let edit = if changes.is_empty() {
            None
        } else {
            match rename_edit(&snapshot, &inner.snapshot(), &path, inner.document_changes.load(Ordering::SeqCst), changes) {
                Ok(edit) => Some(edit),
                Err(_) => continue,
            }
        };
        let diagnostics = diagnostic.map(|(range, message)| {
            vec![Diagnostic { range, message, source: Some("ebe".to_string()), ..Diagnostic::default() }]
        });
        let command = fix.command.map(|name| Command { title: fix.title.clone(), command: name, arguments: None });
        actions.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: fix.title,
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics,
            edit,
            command,
            is_preferred: fix.preferred.then_some(true),
            ..CodeAction::default()
        }));
    }
    Ok(Some(actions))
}

fn rename_edit(
    snapshot: &super::OpenBuffers,
    current: &super::OpenBuffers,
    path: &std::path::Path,
    document_changes: bool,
    changes: Vec<(PathBuf, Url, Vec<TextEdit>)>,
) -> Result<WorkspaceEdit> {
    if !snapshot.same_document(current, path)
        || changes.iter().any(|(file, _, _)| !snapshot.same_document(current, file))
    {
        return Err(Error::content_modified());
    }
    if document_changes {
        let edits = changes.into_iter().map(|(file, uri, edits)| TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier { uri, version: snapshot.version(&file) },
            edits: edits.into_iter().map(OneOf::Left).collect(),
        }).collect();
        Ok(WorkspaceEdit { document_changes: Some(DocumentChanges::Edits(edits)), ..WorkspaceEdit::default() })
    } else {
        let changes = changes.into_iter().map(|(_, uri, edits)| (uri, edits)).collect::<HashMap<_, _>>();
        Ok(WorkspaceEdit { changes: Some(changes), ..WorkspaceEdit::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::OpenBuffers;

    #[test]
    fn rename_rejects_an_affected_buffer_that_changed_after_analysis() {
        // absolute paths, which a `file:` address needs
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let source = PathBuf::from(format!("{root}source.ebe"));
        let affected = PathBuf::from(format!("{root}other.ebe"));
        let mut before = OpenBuffers::default();
        before.text.insert(affected.clone(), Arc::from("original text"));
        before.versions.insert(affected.clone(), 1);
        let changes = || vec![(affected.clone(), Url::from_file_path(&affected).unwrap(), Vec::new())];
        let mut after = before.clone();
        assert!(rename_edit(&before, &after, &source, true, changes()).is_ok());
        // A reopened buffer can reuse the same version, even when its text differs.
        after.text.insert(affected.clone(), Arc::from("new text"));
        for versioned in [true, false] {
            assert_eq!(
                rename_edit(&before, &after, &source, versioned, changes()).unwrap_err().code,
                Error::content_modified().code,
            );
        }
    }
}
