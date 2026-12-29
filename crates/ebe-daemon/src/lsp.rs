//! Language server: one tower-lsp service per editor connection, all sharing the engine.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use ebe_engine::{Code, EditorBuffers, Engine, Session, Severity, Span};
use ebe_ide::{IdeSession, TokenKind};
use tokio::sync::{Notify, oneshot, watch};
use tower_lsp::jsonrpc::{Request, Response, Result};
use tower_lsp::lsp_types::request::{GotoTypeDefinitionParams, GotoTypeDefinitionResponse};
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer, LspService, Server};
use tower_service::Service;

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
    let (service, socket) = LspService::build(|client| Backend {
        inner: Arc::new(Inner {
            client,
            shared: shared.clone(),
            utf8: AtomicBool::new(false),
            document_changes: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            client_commands: Mutex::new(Vec::new()),
            codicons: AtomicBool::new(false),
            buffers: buffers.clone(),
            closed: closed.clone(),
            closed_signal: closed_signal.clone(),
            diagnostics_requested: Notify::new(),
            trace_timings: std::env::var_os("EBE_LSP_TIMINGS").is_some(),
        }),
    })
    .custom_method("ebe/slice", Backend::ebe_slice)
    .custom_method("ebe/typeLayout", Backend::ebe_type_layout)
    .finish();
    let service = ExitService { inner: service, exit: exit.clone() };
    tokio::select! {
        _ = closing.changed() => {}
        _ = Server::new(read, write, socket).serve(service) => {}
        _ = exit.notified() => {}
    }
    closed.store(true, Ordering::SeqCst);
    closed_signal.notify_one();
    *buffers.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(OpenBuffers::default());
}

/// The transport keeps reading after tower-lsp handles an exit notification. The answer to
/// `initialize` is completed here with what the protocol types of the library leave out.
struct ExitService<S> {
    inner: S,
    exit: Arc<Notify>,
}

impl<S> Service<Request> for ExitService<S>
where
    S: Service<Request, Response = Option<Response>>,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = std::result::Result<S::Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<std::result::Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        if request.method() == "exit" && request.id().is_none() && request.params().is_none() {
            self.exit.notify_one();
        }
        let initialize = request.method() == "initialize";
        let answer = self.inner.call(request);
        Box::pin(async move {
            let response = answer.await?;
            Ok(if initialize { response.map(with_type_hierarchy) } else { response })
        })
    }
}

/// The answer to `initialize` with `typeHierarchyProvider`, where clients look for it: the
/// capabilities of `lsp-types` 0.94 have no field for it, though the requests are served.
fn with_type_hierarchy(response: Response) -> Response {
    let (id, result) = response.into_parts();
    match result {
        Ok(mut value) => {
            if let Some(capabilities) =
                value.get_mut("capabilities").and_then(|c| c.as_object_mut())
            {
                capabilities
                    .insert("typeHierarchyProvider".to_string(), serde_json::Value::Bool(true));
            }
            Response::from_ok(id, value)
        }
        Err(error) => Response::from_error(id, error),
    }
}

/// The commands of code lenses, which the server cannot run: an editor says in the
/// `clientCommands` of its `initializationOptions` which of them it runs itself.
pub(crate) const RUN_TEST: &str = "ebe.runTest";
pub(crate) const DEBUG_TEST: &str = "ebe.debugTest";
pub(crate) const RUN_EXAMPLE: &str = "ebe.runExample";
pub(crate) const RUN_DOC_TEST: &str = "ebe.runDocTest";
const LENS_COMMANDS: &[&str] = &[RUN_TEST, DEBUG_TEST, RUN_EXAMPLE, RUN_DOC_TEST];
/// What the server runs on `workspace/executeCommand`: `ebe fetch` in the project.
pub(crate) const FETCH: &str = "ebe.fetch";
/// The command an editor that has several servers running registers once, to send `FETCH`
/// to the server of the project given as its argument.
pub(crate) const CLIENT_FETCH: &str = "ebe.fetchDependencies";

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
    /// The commands the editor said it runs itself (`clientCommands`).
    client_commands: Mutex<Vec<String>>,
    /// Whether titles may have icons as `$(play)` (`codicons`).
    codicons: AtomicBool,
    buffers: Arc<Mutex<Arc<OpenBuffers>>>,
    closed: Arc<AtomicBool>,
    closed_signal: Arc<Notify>,
    diagnostics_requested: Notify,
    trace_timings: bool,
}

struct Backend {
    inner: Arc<Inner>,
}

impl Backend {
    async fn ebe_slice(
        &self,
        params: features::EbeSliceParams,
    ) -> Result<Option<features::EbeSliceResponse>> {
        Ok(features::ebe_slice(&self.inner, params).await)
    }

    async fn ebe_type_layout(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<ebe_inspect_model::TypeLayout>> {
        Ok(features::ebe_type_layout(&self.inner, params).await)
    }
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
        starts.extend(text.match_indices(['\r', '\n']).filter_map(|(i, ending)| {
            (ending == "\n" || text.as_bytes().get(i + 1) != Some(&b'\n')).then_some(i as u32 + 1)
        }));
        LineIndex { text, starts, utf8 }
    }

    fn line_end(&self, line: usize) -> usize {
        let Some(next) = self.starts.get(line + 1) else { return self.text.len() };
        let start = self.starts[line] as usize;
        start + self.text[start..*next as usize].trim_end_matches(['\r', '\n']).len()
    }

    fn units(&self, s: &str) -> u32 {
        if self.utf8 { s.len() as u32 } else { s.encode_utf16().count() as u32 }
    }

    fn position(&self, offset: u32) -> Position {
        let offset = (offset as usize).min(self.text.len());
        let line = self.starts.partition_point(|s| *s as usize <= offset) - 1;
        let start = self.starts[line] as usize;
        let mut end = offset.min(self.line_end(line));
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
        let line = &self.text[start as usize..self.line_end(pos.line as usize)];
        if self.utf8 {
            let mut column = (pos.character as usize).min(line.len());
            while !line.is_char_boundary(column) {
                column -= 1;
            }
            return start + column as u32;
        }
        let mut units = 0;
        for (i, ch) in line.char_indices() {
            units += ch.len_utf16() as u32;
            if units > pos.character {
                return start + i as u32;
            }
        }
        start + line.len() as u32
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
    uri.path()
        .rsplit('/')
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("/")
}

impl Inner {
    fn utf8(&self) -> bool {
        self.utf8.load(Ordering::SeqCst)
    }

    /// Whether the editor runs `command` itself.
    fn client_runs(&self, command: &str) -> bool {
        self.client_commands.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|c| c == command)
    }

    /// A title with its icon, for an editor that draws `$(name)` as one.
    fn titled(&self, icon: &str, title: &str) -> String {
        if self.codicons.load(Ordering::SeqCst) {
            format!("$({icon}) {title}")
        } else {
            title.to_string()
        }
    }

    /// Run a blocking engine call off the async runtime.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Engine) -> T + Send + 'static,
    ) -> Option<T> {
        let engine = self.shared.engine.clone();
        let result =
            tokio::task::spawn_blocking(move || ebe_engine::ice::catch(|| f(&engine))).await;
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
        self.query_named("query", buffers, f).await
    }

    async fn query_named<T: Send + 'static>(
        self: &Arc<Self>,
        method: &'static str,
        buffers: Arc<OpenBuffers>,
        f: impl FnOnce(&mut Session<'_>) -> T + Send + 'static,
    ) -> Option<T> {
        let queued = Instant::now();
        let trace_timings = self.trace_timings;
        self.blocking(move |engine| {
            engine.with_editor(&buffers.text, |session| {
                let started = Instant::now();
                let result = f(session);
                if trace_timings {
                    log(
                        "timing",
                        format_args!(
                            "{method} queue_us={} analysis_us={}",
                            (started - queued).as_micros(),
                            started.elapsed().as_micros()
                        ),
                    );
                }
                result
            })
        })
        .await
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
    fn schedule_diagnostics(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.diagnostics_requested.notify_one();
    }

    async fn diagnostics_loop(self: &Arc<Self>, mut revisions: watch::Receiver<u64>) {
        let changed = async |revisions: &mut watch::Receiver<u64>| {
            tokio::select! {
                _ = self.diagnostics_requested.notified() => {}
                _ = revisions.changed() => {}
            }
        };
        let mut published = HashMap::new();
        self.schedule_diagnostics();
        loop {
            changed(&mut revisions).await;
            loop {
                tokio::select! {
                    biased;
                    _ = changed(&mut revisions) => {}
                    _ = tokio::time::sleep(Duration::from_millis(150)) => break,
                }
            }
            let disk_revision = *revisions.borrow_and_update();
            let generation = self.generation.load(Ordering::SeqCst);
            self.publish_diagnostics(generation, disk_revision, &mut published).await;
        }
    }

    fn diagnostics_current(&self, generation: u64, disk_revision: u64) -> bool {
        !self.closed.load(Ordering::SeqCst)
            && self.generation.load(Ordering::SeqCst) == generation
            && *self.shared.disk_revision.borrow() == disk_revision
    }

    async fn publish_diagnostics(
        self: &Arc<Self>,
        generation: u64,
        disk_revision: u64,
        published: &mut HashMap<PathBuf, PublishedDiagnostics>,
    ) {
        let utf8 = self.utf8();
        let buffers = self.snapshot();
        if !self.diagnostics_current(generation, disk_revision) {
            return;
        }
        let inner = self.clone();
        let Some(Some(all)) = self
            .query_named("diagnostics", buffers.clone(), move |session| {
                if !inner.diagnostics_current(generation, disk_revision) {
                    return None;
                }
                let diagnostics = session.diagnostics();
                Some(
                    diagnostics
                        .into_iter()
                        .filter(|(_, diags)| !diags.is_empty())
                        .map(|(path, diags)| {
                            // a manifest is no source of the program: its problems are placed
                            // in the file as it is on disk
                            let text = session
                                .source(&path)
                                .or_else(|| std::fs::read_to_string(&path).ok().map(Into::into))
                                .unwrap_or_default();
                            let index = LineIndex::new(&text, utf8);
                            let uri = Url::from_file_path(&path).ok();
                            let lsp: Vec<Diagnostic> = diags
                                .iter()
                                .map(|d| {
                                    // the related places are in the same file
                                    let related =
                                        uri.as_ref().filter(|_| !d.notes.is_empty()).map(|uri| {
                                            d.notes
                                                .iter()
                                                .map(|(span, message)| {
                                                    DiagnosticRelatedInformation {
                                                        location: Location {
                                                            uri: uri.clone(),
                                                            range: index.range(*span),
                                                        },
                                                        message: message.clone(),
                                                    }
                                                })
                                                .collect()
                                        });
                                    // what is unused or cannot run shows faded
                                    let unnecessary = matches!(
                                        d.code,
                                        Some(
                                            Code::UnusedVariable
                                                | Code::UnusedImport
                                                | Code::Unreachable
                                                | Code::UnneededMut
                                                | Code::DeadCode
                                                | Code::UnusedField
                                                | Code::UnusedVariant
                                                | Code::UnusedAssignment
                                        )
                                    );
                                    Diagnostic {
                                        range: index.range(d.span),
                                        severity: Some(match d.severity {
                                            Severity::Error => DiagnosticSeverity::ERROR,
                                            Severity::Warning => DiagnosticSeverity::WARNING,
                                        }),
                                        code: d.code.map(|c| {
                                            NumberOrString::String(c.as_str().to_string())
                                        }),
                                        source: Some("ebe".to_string()),
                                        message: d.message.clone(),
                                        related_information: related,
                                        tags: if unnecessary {
                                            Some(vec![DiagnosticTag::UNNECESSARY])
                                        } else if d.code == Some(Code::Deprecated) {
                                            Some(vec![DiagnosticTag::DEPRECATED])
                                        } else {
                                            None
                                        },
                                        data: d
                                            .data
                                            .as_ref()
                                            .and_then(|data| serde_json::to_value(data).ok()),
                                        ..Diagnostic::default()
                                    }
                                })
                                .collect();
                            (path, lsp)
                        })
                        .collect::<BTreeMap<_, _>>(),
                )
            })
            .await
        else {
            return;
        };
        let mut all = all;
        for path in published.keys() {
            all.entry(path.clone()).or_default();
        }
        for (path, diagnostics) in all {
            if !self.diagnostics_current(generation, disk_revision) {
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
                log(
                    "publishDiagnostics",
                    format!("{} ({} diagnostics)", shown(&uri), current.diagnostics.len()),
                );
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
        token_types: TokenKind::LEGEND
            .iter()
            .map(|(_, name)| SemanticTokenType::new(name))
            .collect(),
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
        let document_changes = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.workspace_edit.as_ref())
            .and_then(|edit| edit.document_changes)
            .unwrap_or(false);
        self.inner.document_changes.store(document_changes, Ordering::SeqCst);
        let client = params.client_info.as_ref().map_or("unknown client".to_string(), |c| {
            format!("{} {}", c.name, c.version.clone().unwrap_or_default())
        });
        let wants_tokens =
            params.capabilities.text_document.as_ref().is_some_and(|t| t.semantic_tokens.is_some());
        let prepare_rename = params
            .capabilities
            .text_document
            .as_ref()
            .and_then(|document| document.rename.as_ref())
            .and_then(|rename| rename.prepare_support)
            .unwrap_or(false);
        let options = params.initialization_options.as_ref();
        let client_commands: Vec<String> = options
            .and_then(|o| o.get("clientCommands"))
            .and_then(|c| c.as_array())
            .map(|c| c.iter().filter_map(|name| name.as_str().map(String::from)).collect())
            .unwrap_or_default();
        self.inner.codicons.store(
            options.and_then(|o| o.get("codicons")).and_then(|c| c.as_bool()).unwrap_or(false),
            Ordering::SeqCst,
        );
        *self.inner.client_commands.lock().unwrap_or_else(|e| e.into_inner()) = client_commands;
        // a lens is a command for the editor: only one that runs it is given any
        let lenses = LENS_COMMANDS.iter().any(|command| self.inner.client_runs(command));
        // an editor that routes the fetch itself must not be told of a command by every
        // server it starts: some register each as a command of the whole editor
        let routed_fetch = self.inner.client_runs(CLIENT_FETCH);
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
                type_definition_provider: Some(TypeDefinitionProviderCapability::Simple(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                rename_provider: Some(if prepare_rename {
                    OneOf::Right(RenameOptions {
                        prepare_provider: Some(true),
                        work_done_progress_options: WorkDoneProgressOptions::default(),
                    })
                } else {
                    OneOf::Left(true)
                }),
                inlay_hint_provider: Some(OneOf::Left(true)),
                workspace_symbol_provider: Some(OneOf::Left(true)),
                code_lens_provider: lenses
                    .then_some(CodeLensOptions { resolve_provider: Some(false) }),
                implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
                document_highlight_provider: Some(OneOf::Left(true)),
                folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
                selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        code_action_kinds: Some(vec![
                            CodeActionKind::QUICKFIX,
                            CodeActionKind::REFACTOR_REWRITE,
                            CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
                        ]),
                        ..CodeActionOptions::default()
                    },
                )),
                execute_command_provider: (!routed_fetch).then(|| ExecuteCommandOptions {
                    commands: vec![FETCH.to_string()],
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
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: semantic_legend(),
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            range: Some(false),
                            ..SemanticTokensOptions::default()
                        },
                    ),
                ),
                call_hierarchy_provider: Some(CallHierarchyServerCapability::Simple(true)),
                ..ServerCapabilities::default()
            },
            server_info: Some(ServerInfo {
                name: "ebe".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        let revisions = self.inner.shared.disk_revision.subscribe();
        let inner = self.inner.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = inner.closed_signal.notified() => {}
                _ = inner.diagnostics_loop(revisions) => {}
            }
        });
    }

    async fn shutdown(&self) -> Result<()> {
        log("shutdown", "requested by the client");
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.closed_signal.notify_one();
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
        if let Some(change) =
            params.content_changes.into_iter().last().filter(|change| change.range.is_none())
        {
            log(
                "didChange",
                format!("{} ({} bytes)", shown(&params.text_document.uri), change.text.len()),
            );
            self.inner.update_buffer(
                path,
                BufferUpdate::Change(params.text_document.version, change.text),
            );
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
            .query_named("hover", self.inner.snapshot(), move |session| {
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
        Ok(result
            .map(|data| SemanticTokensResult::Tokens(SemanticTokens { result_id: None, data })))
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

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        Ok(features::prepare_rename(&self.inner, params).await)
    }

    async fn goto_type_definition(
        &self,
        params: GotoTypeDefinitionParams,
    ) -> Result<Option<GotoTypeDefinitionResponse>> {
        Ok(features::type_definition(&self.inner, params.text_document_position_params)
            .await
            .map(GotoDefinitionResponse::Scalar))
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        Ok(features::code_lens(&self.inner, params).await)
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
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

    async fn document_highlight(
        &self,
        params: DocumentHighlightParams,
    ) -> Result<Option<Vec<DocumentHighlight>>> {
        Ok(features::document_highlight(&self.inner, params).await)
    }

    async fn folding_range(&self, params: FoldingRangeParams) -> Result<Option<Vec<FoldingRange>>> {
        Ok(features::folding_range(&self.inner, params).await)
    }

    async fn selection_range(
        &self,
        params: SelectionRangeParams,
    ) -> Result<Option<Vec<SelectionRange>>> {
        Ok(features::selection_range(&self.inner, params).await)
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        features::inlay_hint(&self.inner, params).await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        features::code_action(&self.inner, params).await
    }

    async fn execute_command(
        &self,
        params: ExecuteCommandParams,
    ) -> Result<Option<serde_json::Value>> {
        if params.command != FETCH {
            return Err(tower_lsp::jsonrpc::Error::method_not_found());
        }
        // what the command line does before a build; the daemon never fetches by itself
        let root = self.inner.shared.engine.root().to_path_buf();
        let exe = std::env::current_exe()
            .map_err(|e| tower_lsp::jsonrpc::Error::invalid_params(e.to_string()))?;
        let out = tokio::task::spawn_blocking(move || {
            std::process::Command::new(exe)
                .arg("fetch")
                .current_dir(root)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
        })
        .await
        .map_err(|e| tower_lsp::jsonrpc::Error::invalid_params(e.to_string()))?
        .map_err(|e| tower_lsp::jsonrpc::Error::invalid_params(e.to_string()))?;
        let text =
            String::from_utf8_lossy(if out.status.success() { &out.stdout } else { &out.stderr })
                .trim()
                .to_string();
        let kind = if out.status.success() { MessageType::INFO } else { MessageType::ERROR };
        self.inner
            .client
            .show_message(
                kind,
                if text.is_empty() { "Fetched the git dependencies".to_string() } else { text },
            )
            .await;
        Ok(None)
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        features::formatting(&self.inner, params).await
    }

    async fn prepare_call_hierarchy(
        &self,
        params: CallHierarchyPrepareParams,
    ) -> Result<Option<Vec<CallHierarchyItem>>> {
        Ok(features::prepare_call_hierarchy(&self.inner, params).await)
    }

    async fn incoming_calls(
        &self,
        params: CallHierarchyIncomingCallsParams,
    ) -> Result<Option<Vec<CallHierarchyIncomingCall>>> {
        Ok(features::incoming_calls(&self.inner, params).await)
    }

    async fn outgoing_calls(
        &self,
        params: CallHierarchyOutgoingCallsParams,
    ) -> Result<Option<Vec<CallHierarchyOutgoingCall>>> {
        Ok(features::outgoing_calls(&self.inner, params).await)
    }

    async fn prepare_type_hierarchy(
        &self,
        params: TypeHierarchyPrepareParams,
    ) -> Result<Option<Vec<TypeHierarchyItem>>> {
        Ok(features::prepare_type_hierarchy(&self.inner, params).await)
    }

    async fn supertypes(
        &self,
        params: TypeHierarchySupertypesParams,
    ) -> Result<Option<Vec<TypeHierarchyItem>>> {
        Ok(features::supertypes(&self.inner, params).await)
    }

    async fn subtypes(
        &self,
        params: TypeHierarchySubtypesParams,
    ) -> Result<Option<Vec<TypeHierarchyItem>>> {
        Ok(features::subtypes(&self.inner, params).await)
    }
}

/// Delta-encode tokens as the protocol requires. Tokens spanning several lines are split.
fn encode_tokens(text: &str, utf8: bool, tokens: &[ebe_ide::SemanticToken]) -> Vec<SemanticToken> {
    let index = LineIndex::new(text, utf8);
    let mut out = Vec::with_capacity(tokens.len());
    let (mut prev_line, mut prev_start) = (0u32, 0u32);
    for token in tokens {
        let (start, end) = (token.span.0 as usize, (token.span.1 as usize).min(text.len()));
        let first = index.starts.partition_point(|s| *s as usize <= start) - 1;
        let last = index.starts.partition_point(|s| (*s as usize) < end);
        for line in first..last {
            let start = start.max(index.starts[line] as usize);
            let line_end = end.min(index.line_end(line));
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
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_positions_exclude_line_endings_and_snap_to_character_boundaries() {
        for (utf8, width) in [(true, 5), (false, 3)] {
            let index = LineIndex::new("a😀\r\nb\r", utf8);
            assert_eq!(index.offset(Position::new(0, 2)), 1);
            assert_eq!(index.offset(Position::new(0, 99)), 5);
            assert_eq!(index.position(5), Position::new(0, width));
            assert_eq!(index.position(6), Position::new(0, width));
            assert_eq!(index.position(7), Position::new(1, 0));
            assert_eq!(index.offset(Position::new(1, 99)), 8);
            assert_eq!(index.position(9), Position::new(2, 0));
        }
    }
}
