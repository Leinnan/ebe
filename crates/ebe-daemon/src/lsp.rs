//! Language server: one tower-lsp service per editor connection, all sharing the engine.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ebe_engine::{Code, EditorBuffers, Engine, Session, Severity, Span};
use ebe_ide::{IdeSession, TokenKind};
use tokio::sync::{Notify, oneshot, watch};
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer, LspService, Server};

mod features;

use crate::server::Shared;

pub(crate) async fn serve(
    stream: crate::transport::Stream,
    shared: Arc<Shared>,
    mut closing: watch::Receiver<bool>,
) {
    let (read, write) = stream.into_split();
    let closed = Arc::new(AtomicBool::new(false));
    let closed_signal = Arc::new(Notify::new());
    let buffers = Arc::new(Mutex::new(Arc::new(OpenBuffers::default())));
    let exit = Arc::new(Notify::new());
    let exit_for_backend = exit.clone();
    let (service, socket) = LspService::new(|client| Backend {
        inner: Arc::new(Inner {
            client,
            shared: shared.clone(),
            utf8: AtomicBool::new(false),
            document_changes: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            buffers: buffers.clone(),
            published: tokio::sync::Mutex::new(HashMap::new()),
            closed: closed.clone(),
            closed_signal: closed_signal.clone(),
            exit: exit_for_backend,
        }),
    });
    // tower-lsp keeps serving until the client closes its end of the stream. Editors that wait
    // for the server process to exit after `shutdown`/`exit` without closing stdin would wait
    // forever, so the connection is also closed when the client sends `exit` or shortly after
    // a shutdown has been answered.
    let read = ExitWatch { inner: read, tail: Vec::new(), exit: exit.clone() };
    tokio::select! {
        _ = closing.changed() => {}
        _ = Server::new(read, write, socket).serve(service) => {}
        _ = exit.notified() => {
            // leave time for a pending shutdown response to be written
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    closed.store(true, Ordering::SeqCst);
    closed_signal.notify_one();
    *buffers.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(OpenBuffers::default());
}

/// Passes the client's bytes through and signals when an `exit` notification goes by.
/// tower-lsp handles `exit` internally and offers no hook for it.
struct ExitWatch<R> {
    inner: R,
    /// The last few bytes seen, so a match across two reads is still found.
    tail: Vec<u8>,
    exit: Arc<Notify>,
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for ExitWatch<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let this = &mut *self;
        let result = std::pin::Pin::new(&mut this.inner).poll_read(cx, buf);
        if let std::task::Poll::Ready(Ok(())) = &result {
            this.tail.extend_from_slice(&buf.filled()[before..]);
            // An unescaped `"method":"exit"` can only be the notification itself: inside any
            // string value the quotes would be escaped.
            let compact: Vec<u8> =
                this.tail.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            const NEEDLE: &[u8] = b"\"method\":\"exit\"";
            if compact.windows(NEEDLE.len()).any(|w| w == NEEDLE) {
                this.exit.notify_one();
            }
            let keep = this.tail.len().saturating_sub(64);
            this.tail.drain(..keep);
        }
        result
    }
}

#[derive(Clone, Default)]
struct OpenBuffers {
    text: EditorBuffers,
    versions: HashMap<PathBuf, i32>,
}

impl OpenBuffers {
    fn version(&self, path: &std::path::Path) -> Option<i32> {
        self.versions.get(path).copied()
    }

    fn same_document(&self, other: &Self, path: &std::path::Path) -> bool {
        // Every accepted change gets a new allocation. Reopening can reuse an LSP
        // version number and should still invalidate a response from the old buffer.
        match (self.text.get(path), other.text.get(path)) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        }
    }
}

enum BufferUpdate {
    Open(i32, String),
    Change(i32, String),
    Close,
}

#[derive(PartialEq, Eq)]
struct PublishedDiagnostics {
    version: Option<i32>,
    diagnostics: Vec<Diagnostic>,
}

struct Inner {
    client: Client,
    shared: Arc<Shared>,
    /// Whether positions are exchanged in UTF-8 (otherwise UTF-16) code units.
    utf8: AtomicBool,
    document_changes: AtomicBool,
    /// Bumped on every change; lets a newer request supersede a pending diagnostics run.
    generation: AtomicU64,
    buffers: Arc<Mutex<Arc<OpenBuffers>>>,
    published: tokio::sync::Mutex<HashMap<PathBuf, PublishedDiagnostics>>,
    closed: Arc<AtomicBool>,
    closed_signal: Arc<Notify>,
    /// Signalled shortly after `shutdown` to close the connection.
    exit: Arc<Notify>,
}

struct Backend {
    inner: Arc<Inner>,
}

/// Converts between byte offsets and LSP positions for one document.
struct LineIndex<'a> {
    text: &'a str,
    starts: Vec<u32>,
    utf8: bool,
}

impl<'a> LineIndex<'a> {
    fn new(text: &'a str, utf8: bool) -> Self {
        let mut starts = vec![0u32];
        starts.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1));
        LineIndex { text, starts, utf8 }
    }

    fn units(&self, s: &str) -> u32 {
        if self.utf8 { s.len() as u32 } else { s.encode_utf16().count() as u32 }
    }

    fn position(&self, offset: u32) -> Position {
        let offset = (offset as usize).min(self.text.len());
        let line = self.starts.partition_point(|s| *s as usize <= offset) - 1;
        let start = self.starts[line] as usize;
        let mut end = offset;
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        Position { line: line as u32, character: self.units(&self.text[start..end]) }
    }

    fn range(&self, span: Span) -> Range {
        Range { start: self.position(span.0), end: self.position(span.1) }
    }

    fn offset(&self, pos: Position) -> u32 {
        let Some(start) = self.starts.get(pos.line as usize).copied() else {
            return self.text.len() as u32;
        };
        let line_end = self
            .starts
            .get(pos.line as usize + 1)
            .map_or(self.text.len(), |s| *s as usize);
        let line = &self.text[start as usize..line_end];
        let mut units = 0;
        for (i, ch) in line.char_indices() {
            if units >= pos.character {
                return start + i as u32;
            }
            units += if self.utf8 { ch.len_utf8() as u32 } else { ch.len_utf16() as u32 };
        }
        start + line.trim_end_matches('\n').len() as u32
    }
}

fn file_path(uri: &Url) -> Option<PathBuf> {
    uri.to_file_path().ok()
}

/// One line per language-server event in `.ebe/daemon.log`, to see what an editor asks for.
fn log(event: &str, detail: impl std::fmt::Display) {
    eprintln!("lsp {event}: {detail}");
}

fn shown(uri: &Url) -> String {
    uri.path().rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/")
}

impl Inner {
    fn utf8(&self) -> bool {
        self.utf8.load(Ordering::SeqCst)
    }

    /// Run a blocking engine call off the async runtime.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Engine) -> T + Send + 'static,
    ) -> Option<T> {
        let engine = self.shared.engine.clone();
        let result = tokio::task::spawn_blocking(move || ebe_engine::ice::catch(|| f(&engine))).await;
        let error = match result {
            Ok(Ok(value)) => return Some(value),
            Ok(Err(ice)) => ice.to_string(),
            Err(e) => format!("internal compiler error: {e}"),
        };
        // an editor shows these in its output for the language server; the request itself
        // gets an empty answer, and the next one starts from what the engine had read
        log("error", &error);
        self.client.log_message(MessageType::ERROR, error).await;
        None
    }

    async fn query<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Session<'_>) -> T + Send + 'static,
    ) -> Option<T> {
        self.query_with(self.snapshot(), f).await
    }

    fn snapshot(&self) -> Arc<OpenBuffers> {
        self.buffers.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    async fn query_with<T: Send + 'static>(
        self: &Arc<Self>,
        buffers: Arc<OpenBuffers>,
        f: impl FnOnce(&mut Session<'_>) -> T + Send + 'static,
    ) -> Option<T> {
        self.blocking(move |engine| engine.with_editor(&buffers.text, f)).await
    }

    fn update_buffer(self: &Arc<Self>, path: PathBuf, update: BufferUpdate) {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        let mut buffers = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        let current = buffers.version(&path);
        match update {
            BufferUpdate::Open(..) if current.is_some() => return,
            BufferUpdate::Change(version, _) if current.is_none_or(|old| version <= old) => return,
            BufferUpdate::Close if current.is_none() => return,
            BufferUpdate::Open(version, text) | BufferUpdate::Change(version, text) => {
                let buffers = Arc::make_mut(&mut buffers);
                buffers.versions.insert(path.clone(), version);
                buffers.text.insert(path, Arc::from(text));
            }
            BufferUpdate::Close => {
                let buffers = Arc::make_mut(&mut buffers);
                buffers.versions.remove(&path);
                buffers.text.remove(&path);
            }
        }
        self.schedule_diagnostics();
    }

    /// Recompute diagnostics shortly after the latest change and publish what differs.
    fn schedule_diagnostics(self: &Arc<Self>) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if this.generation.load(Ordering::SeqCst) != generation {
                return; // superseded by a newer edit
            }
            this.publish_diagnostics(generation).await;
        });
    }

    async fn publish_diagnostics(self: &Arc<Self>, generation: u64) {
        let utf8 = self.utf8();
        let buffers = self.snapshot();
        let Some(all) = self
            .query_with(buffers.clone(), move |session| {
                let diagnostics = session.diagnostics();
                diagnostics
                    .into_iter()
                    .filter(|(_, diags)| !diags.is_empty())
                    .map(|(path, diags)| {
                        let text = session.source(&path).unwrap_or_default();
                        let index = LineIndex::new(&text, utf8);
                        let uri = Url::from_file_path(&path).ok();
                        let lsp: Vec<Diagnostic> = diags
                            .iter()
                            .map(|d| {
                                // the related places are in the same file
                                let related = uri.as_ref().filter(|_| !d.notes.is_empty()).map(|uri| {
                                    d.notes
                                        .iter()
                                        .map(|(span, message)| DiagnosticRelatedInformation {
                                            location: Location { uri: uri.clone(), range: index.range(*span) },
                                            message: message.clone(),
                                        })
                                        .collect()
                                });
                                // what is unused or cannot run shows faded
                                let unnecessary = matches!(
                                    d.code,
                                    Some(Code::UnusedVariable | Code::UnusedImport | Code::Unreachable | Code::UnneededMut)
                                );
                                Diagnostic {
                                    range: index.range(d.span),
                                    severity: Some(match d.severity {
                                        Severity::Error => DiagnosticSeverity::ERROR,
                                        Severity::Warning => DiagnosticSeverity::WARNING,
                                    }),
                                    code: d.code.map(|c| NumberOrString::String(c.as_str().to_string())),
                                    source: Some("ebe".to_string()),
                                    message: d.message.clone(),
                                    related_information: related,
                                    tags: unnecessary.then(|| vec![DiagnosticTag::UNNECESSARY]),
                                    data: d.data.as_ref().and_then(|data| serde_json::to_value(data).ok()),
                                    ..Diagnostic::default()
                                }
                            })
                            .collect();
                        (path, lsp)
                    })
                    .collect::<BTreeMap<_, _>>()
            })
            .await
        else {
            return;
        };
        // Serialize publication even when an older computation took longer to finish.
        let mut published = self.published.lock().await;
        let mut all = all;
        for path in published.keys() {
            all.entry(path.clone()).or_default();
        }
        for (path, diagnostics) in all {
            if self.closed.load(Ordering::SeqCst) || self.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            let version = buffers.version(&path);
            let current = PublishedDiagnostics { version, diagnostics };
            if published.get(&path).is_some_and(|old| *old == current)
                || (!published.contains_key(&path) && current.diagnostics.is_empty())
            {
                continue;
            }
            if let Ok(uri) = Url::from_file_path(&path) {
                log("publishDiagnostics", format!("{} ({} diagnostics)", shown(&uri), current.diagnostics.len()));
                let diagnostics = current.diagnostics.clone();
                if diagnostics.is_empty() {
                    published.remove(&path);
                } else {
                    published.insert(path, current);
                }
                self.client.publish_diagnostics(uri, diagnostics, version).await;
            }
        }
    }
}

fn semantic_legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: TokenKind::LEGEND.iter().map(|(_, name)| SemanticTokenType::new(name)).collect(),
        token_modifiers: ebe_ide::MODIFIERS.iter().map(|m| SemanticTokenModifier::new(m)).collect(),
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let utf8 = params
            .capabilities
            .general
            .as_ref()
            .and_then(|g| g.position_encodings.as_ref())
            .is_some_and(|e| e.contains(&PositionEncodingKind::UTF8));
        self.inner.utf8.store(utf8, Ordering::SeqCst);
        let document_changes = params.capabilities.workspace.as_ref()
            .and_then(|workspace| workspace.workspace_edit.as_ref())
            .and_then(|edit| edit.document_changes)
            .unwrap_or(false);
        self.inner.document_changes.store(document_changes, Ordering::SeqCst);
        let client = params
            .client_info
            .as_ref()
            .map_or("unknown client".to_string(), |c| {
                format!("{} {}", c.name, c.version.clone().unwrap_or_default())
            });
        let wants_tokens = params
            .capabilities
            .text_document
            .as_ref()
            .is_some_and(|t| t.semantic_tokens.is_some());
        log(
            "initialize",
            format!(
                "{client}, positions in {}, semantic tokens {}",
                if utf8 { "utf-8" } else { "utf-16" },
                if wants_tokens { "supported" } else { "not supported" }
            ),
        );
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                position_encoding: Some(if utf8 {
                    PositionEncodingKind::UTF8
                } else {
                    PositionEncodingKind::UTF16
                }),
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        save: Some(TextDocumentSyncSaveOptions::Supported(true)),
                        ..TextDocumentSyncOptions::default()
                    },
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                rename_provider: Some(OneOf::Left(true)),
                inlay_hint_provider: Some(OneOf::Left(true)),
                workspace_symbol_provider: Some(OneOf::Left(true)),
                code_lens_provider: Some(CodeLensOptions { resolve_provider: Some(false) }),
                implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
                document_highlight_provider: Some(OneOf::Left(true)),
                folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
                selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
                    code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                    ..CodeActionOptions::default()
                })),
                execute_command_provider: Some(ExecuteCommandOptions {
                    commands: vec!["ebe.fetch".to_string()],
                    ..ExecuteCommandOptions::default()
                }),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![".".to_string(), ":".to_string()]),
                    ..CompletionOptions::default()
                }),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".to_string(), ",".to_string()]),
                    ..SignatureHelpOptions::default()
                }),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(SemanticTokensOptions {
                        legend: semantic_legend(),
                        full: Some(SemanticTokensFullOptions::Bool(true)),
                        range: Some(false),
                        ..SemanticTokensOptions::default()
                    }),
                ),
                ..ServerCapabilities::default()
            },
            server_info: Some(ServerInfo {
                name: "ebe".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        let mut revisions = self.inner.shared.disk_revision.subscribe();
        self.inner.schedule_diagnostics();
        let inner = self.inner.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = inner.closed_signal.notified() => break,
                    revision = revisions.changed() => {
                        if revision.is_err() { break; }
                        inner.schedule_diagnostics();
                    }
                }
            }
        });
    }

    async fn shutdown(&self) -> Result<()> {
        log("shutdown", "requested by the client");
        let exit = self.inner.exit.clone();
        tokio::spawn(async move {
            // leave time for the shutdown response (and the client's `exit`) to go through
            tokio::time::sleep(Duration::from_millis(250)).await;
            exit.notify_one();
        });
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        if let Some(path) = file_path(&doc.uri) {
            log("didOpen", shown(&doc.uri));
            self.inner.update_buffer(path, BufferUpdate::Open(doc.version, doc.text));
        }
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let Some(path) = file_path(&params.text_document.uri) else { return };
        // full sync: the last change carries the whole document
        if let Some(change) = params.content_changes.into_iter().last() {
            log(
                "didChange",
                format!("{} ({} bytes)", shown(&params.text_document.uri), change.text.len()),
            );
            self.inner.update_buffer(path, BufferUpdate::Change(params.text_document.version, change.text));
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        log("didSave", shown(&params.text_document.uri));
        let (refresh, completed) = oneshot::channel();
        if self.inner.shared.refresh_requested.send(refresh).is_ok() && completed.await.is_ok() {
            self.inner.schedule_diagnostics();
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        if let Some(path) = file_path(&params.text_document.uri) {
            log("didClose", shown(&params.text_document.uri));
            self.inner.update_buffer(path, BufferUpdate::Close);
        }
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let pos = params.text_document_position_params;
        let Some(path) = file_path(&pos.text_document.uri) else { return Ok(None) };
        let utf8 = self.inner.utf8();
        let result = self
            .inner
            .query(move |session| {
                let text = session.source(&path)?;
                let index = LineIndex::new(&text, utf8);
                let hover = session.hover(&path, index.offset(pos.position))?;
                Some(Hover {
                    contents: HoverContents::Markup(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: hover.contents,
                    }),
                    range: Some(index.range(hover.span)),
                })
            })
            .await
            .flatten();
        log(
            "hover",
            format!(
                "{}:{}:{} -> {}",
                shown(&pos.text_document.uri),
                pos.position.line + 1,
                pos.position.character + 1,
                if result.is_some() { "answered" } else { "nothing here" }
            ),
        );
        Ok(result)
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let pos = params.text_document_position_params;
        let Some(path) = file_path(&pos.text_document.uri) else { return Ok(None) };
        let utf8 = self.inner.utf8();
        let result = self
            .inner
            .query(move |session| {
                let text = session.source(&path)?;
                let offset = LineIndex::new(&text, utf8).offset(pos.position);
                let target = session.definition(&path, offset)?;
                let target_text = session.source(&target.path)?;
                let range = LineIndex::new(&target_text, utf8).range(target.span);
                let uri = Url::from_file_path(&target.path).ok()?;
                Some(GotoDefinitionResponse::Scalar(Location { uri, range }))
            })
            .await
            .flatten();
        log(
            "definition",
            format!(
                "{}:{}:{} -> {}",
                shown(&pos.text_document.uri),
                pos.position.line + 1,
                pos.position.character + 1,
                match &result {
                    Some(GotoDefinitionResponse::Scalar(l)) => {
                        format!("{}:{}", shown(&l.uri), l.range.start.line + 1)
                    }
                    _ => "nothing here".to_string(),
                }
            ),
        );
        Ok(result)
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let Some(path) = file_path(&params.text_document.uri) else { return Ok(None) };
        let utf8 = self.inner.utf8();
        let result = self
            .inner
            .query(move |session| {
                let text = session.source(&path)?;
                let tokens = session.semantic_tokens(&path);
                Some(encode_tokens(&text, utf8, &tokens))
            })
            .await
            .flatten();
        log(
            "semanticTokens",
            format!(
                "{} -> {} tokens",
                shown(&params.text_document.uri),
                result.as_ref().map_or(0, |d| d.len())
            ),
        );
        Ok(result.map(|data| SemanticTokensResult::Tokens(SemanticTokens { result_id: None, data })))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        Ok(features::completion(&self.inner, params).await)
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        Ok(features::signature_help(&self.inner, params).await)
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        Ok(features::document_symbol(&self.inner, params).await)
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        Ok(features::references(&self.inner, params).await)
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        features::rename(&self.inner, params).await
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        Ok(features::code_lens(&self.inner, params).await)
    }

    async fn symbol(&self, params: WorkspaceSymbolParams) -> Result<Option<Vec<SymbolInformation>>> {
        Ok(features::workspace_symbol(&self.inner, params).await)
    }

    async fn goto_implementation(
        &self,
        params: request::GotoImplementationParams,
    ) -> Result<Option<request::GotoImplementationResponse>> {
        Ok(features::implementation(&self.inner, params.text_document_position_params)
            .await
            .map(GotoDefinitionResponse::Array))
    }

    async fn document_highlight(&self, params: DocumentHighlightParams) -> Result<Option<Vec<DocumentHighlight>>> {
        Ok(features::document_highlight(&self.inner, params).await)
    }

    async fn folding_range(&self, params: FoldingRangeParams) -> Result<Option<Vec<FoldingRange>>> {
        Ok(features::folding_range(&self.inner, params).await)
    }

    async fn selection_range(&self, params: SelectionRangeParams) -> Result<Option<Vec<SelectionRange>>> {
        Ok(features::selection_range(&self.inner, params).await)
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        features::inlay_hint(&self.inner, params).await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        features::code_action(&self.inner, params).await
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<serde_json::Value>> {
        if params.command != "ebe.fetch" {
            return Err(tower_lsp::jsonrpc::Error::method_not_found());
        }
        // what the command line does before a build; the daemon never fetches by itself
        let root = self.inner.shared.engine.root().to_path_buf();
        let exe = std::env::current_exe().map_err(|e| tower_lsp::jsonrpc::Error::invalid_params(e.to_string()))?;
        let out = tokio::task::spawn_blocking(move || {
            std::process::Command::new(exe).arg("fetch").current_dir(root).env("GIT_TERMINAL_PROMPT", "0").output()
        })
        .await
        .map_err(|e| tower_lsp::jsonrpc::Error::invalid_params(e.to_string()))?
        .map_err(|e| tower_lsp::jsonrpc::Error::invalid_params(e.to_string()))?;
        let text = String::from_utf8_lossy(if out.status.success() { &out.stdout } else { &out.stderr }).trim().to_string();
        let kind = if out.status.success() { MessageType::INFO } else { MessageType::ERROR };
        self.inner.client.show_message(kind, if text.is_empty() { "Fetched the git dependencies".to_string() } else { text }).await;
        Ok(None)
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let Some(path) = file_path(&params.text_document.uri) else { return Ok(None) };
        let utf8 = self.inner.utf8();
        let result = self
            .inner
            .query(move |session| {
                let text = session.source(&path)?;
                let formatted = session.format(&path)?;
                if formatted == *text {
                    return Some(Vec::new());
                }
                let index = LineIndex::new(&text, utf8);
                Some(vec![TextEdit {
                    range: index.range((0, text.len() as u32)),
                    new_text: formatted,
                }])
            })
            .await
            .flatten();
        log(
            "formatting",
            format!(
                "{} -> {}",
                shown(&params.text_document.uri),
                match &result {
                    Some(edits) if edits.is_empty() => "already formatted",
                    Some(_) => "reformatted",
                    None => "skipped (syntax errors)",
                }
            ),
        );
        Ok(result)
    }
}

/// Delta-encode tokens as the protocol requires. Tokens spanning several lines are split.
fn encode_tokens(text: &str, utf8: bool, tokens: &[ebe_ide::SemanticToken]) -> Vec<SemanticToken> {
    let index = LineIndex::new(text, utf8);
    let mut out = Vec::with_capacity(tokens.len());
    let (mut prev_line, mut prev_start) = (0u32, 0u32);
    for token in tokens {
        let (mut start, end) = (token.span.0 as usize, (token.span.1 as usize).min(text.len()));
        while start < end {
            let line_end = text[start..end].find('\n').map_or(end, |i| start + i);
            if line_end > start {
                let pos = index.position(start as u32);
                let length = index.units(&text[start..line_end]);
                let delta_line = pos.line - prev_line;
                let delta_start =
                    if delta_line == 0 { pos.character - prev_start } else { pos.character };
                out.push(SemanticToken {
                    delta_line,
                    delta_start,
                    length,
                    token_type: token.kind.index(),
                    token_modifiers_bitset: token.modifiers,
                });
                prev_line = pos.line;
                prev_start = pos.character;
            }
            start = line_end + 1;
        }
    }
    out
}
