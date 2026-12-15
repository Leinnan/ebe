//! Language-server and editor intelligence built on top of `ebe-engine`: hover,
//! go-to-definition, completion, signature help, references, speculative rename, semantic
//! tokens, inlay hints, folding/selection ranges, formatting, and quick fixes.

mod fixes;
mod ide;
mod layout;
mod reorder;

use std::path::Path;

use ebe_engine::{Engine, Session, Span, View};

pub use fixes::{Fix, ImportCompletion};
pub use ide::{
    Completion, CompletionKind, DocumentSymbol, FileEdits, FoldKind, Hover, InlayHint, InlayKind, Location,
    MODIFIERS, SemanticToken, SignatureHelp, SymbolKind, TokenKind, WorkspaceSymbol,
};

/// IDE query operations on a locked compiler `Session`.
pub trait IdeSession {
    fn hover(&mut self, path: &Path, offset: u32) -> Option<Hover>;
    fn definition(&mut self, path: &Path, offset: u32) -> Option<Location>;
    fn type_definition(&mut self, path: &Path, offset: u32) -> Option<Location>;
    fn format(&mut self, path: &Path) -> Option<String>;
    fn code_actions(&mut self, path: &Path, span: Span) -> Vec<Fix>;
    fn inlay_hints(&mut self, path: &Path, span: Span) -> Vec<InlayHint>;
    fn workspace_symbols(&mut self, query: &str) -> Vec<WorkspaceSymbol>;
    fn implementations(&mut self, path: &Path, offset: u32) -> Vec<Location>;
    fn highlights(&mut self, path: &Path, offset: u32) -> Vec<(Span, bool)>;
    fn folding_ranges(&mut self, path: &Path) -> Vec<(Span, FoldKind)>;
    fn selection_ranges(&mut self, path: &Path, offsets: &[u32]) -> Vec<Vec<Span>>;
    fn semantic_tokens(&mut self, path: &Path) -> Vec<SemanticToken>;
    fn document_symbols(&mut self, path: &Path) -> Vec<DocumentSymbol>;
    fn references(&mut self, path: &Path, offset: u32, with_declaration: bool) -> Vec<Location>;
    fn rename(&mut self, path: &Path, offset: u32, new_name: &str) -> Result<FileEdits, String>;
    fn prepare_rename(&mut self, path: &Path, offset: u32) -> Option<Span>;
    fn completions(&mut self, path: &Path, offset: u32) -> Vec<Completion>;
    fn import_completions(&mut self, path: &Path, offset: u32) -> Option<Vec<ImportCompletion>>;
    fn organize_imports(&mut self, path: &Path) -> Option<Vec<(Span, String)>>;
    fn signature_help(&mut self, path: &Path, offset: u32) -> Option<SignatureHelp>;
}

/// Convenience IDE methods directly on `Engine` (opening an `Editor` session per call).
pub trait IdeEngine {
    fn hover(&self, path: &Path, offset: u32) -> Option<Hover>;
    fn definition(&self, path: &Path, offset: u32) -> Option<Location>;
    fn format(&self, path: &Path, view: View) -> Option<String>;
    fn code_actions(&self, path: &Path, span: Span) -> Vec<Fix>;
    fn inlay_hints(&self, path: &Path, span: Span) -> Vec<InlayHint>;
    fn workspace_symbols(&self, query: &str) -> Vec<WorkspaceSymbol>;
    fn implementations(&self, path: &Path, offset: u32) -> Vec<Location>;
    fn highlights(&self, path: &Path, offset: u32) -> Vec<(Span, bool)>;
    fn folding_ranges(&self, path: &Path) -> Vec<(Span, FoldKind)>;
    fn selection_ranges(&self, path: &Path, offsets: &[u32]) -> Vec<Vec<Span>>;
    fn semantic_tokens(&self, path: &Path) -> Vec<SemanticToken>;
    fn document_symbols(&self, path: &Path) -> Vec<DocumentSymbol>;
    fn references(&self, path: &Path, offset: u32, with_declaration: bool) -> Vec<Location>;
    fn rename(&self, path: &Path, offset: u32, new_name: &str) -> Result<FileEdits, String>;
    fn completions(&self, path: &Path, offset: u32) -> Vec<Completion>;
    fn signature_help(&self, path: &Path, offset: u32) -> Option<SignatureHelp>;
}

impl IdeSession for Session<'_> {
    fn hover(&mut self, path: &Path, offset: u32) -> Option<Hover> {
        ide::Ide(self).hover(path, offset)
    }
    fn definition(&mut self, path: &Path, offset: u32) -> Option<Location> {
        ide::Ide(self).definition(path, offset)
    }
    fn type_definition(&mut self, path: &Path, offset: u32) -> Option<Location> {
        ide::Ide(self).type_definition(path, offset)
    }
    fn format(&mut self, path: &Path) -> Option<String> {
        ide::Ide(self).format(path)
    }
    fn code_actions(&mut self, path: &Path, span: Span) -> Vec<Fix> {
        fixes::FixCx(self).code_actions(path, span)
    }
    fn inlay_hints(&mut self, path: &Path, span: Span) -> Vec<InlayHint> {
        ide::Ide(self).inlay_hints(path, span)
    }
    fn workspace_symbols(&mut self, query: &str) -> Vec<WorkspaceSymbol> {
        ide::Ide(self).workspace_symbols(query)
    }
    fn implementations(&mut self, path: &Path, offset: u32) -> Vec<Location> {
        ide::Ide(self).implementations(path, offset)
    }
    fn highlights(&mut self, path: &Path, offset: u32) -> Vec<(Span, bool)> {
        ide::Ide(self).highlights(path, offset)
    }
    fn folding_ranges(&mut self, path: &Path) -> Vec<(Span, FoldKind)> {
        ide::Ide(self).folding_ranges(path)
    }
    fn selection_ranges(&mut self, path: &Path, offsets: &[u32]) -> Vec<Vec<Span>> {
        ide::Ide(self).selection_ranges(path, offsets)
    }
    fn semantic_tokens(&mut self, path: &Path) -> Vec<SemanticToken> {
        ide::Ide(self).semantic_tokens(path)
    }
    fn document_symbols(&mut self, path: &Path) -> Vec<DocumentSymbol> {
        ide::Ide(self).document_symbols(path)
    }
    fn references(&mut self, path: &Path, offset: u32, with_declaration: bool) -> Vec<Location> {
        ide::Ide(self).references(path, offset, with_declaration)
    }
    fn rename(&mut self, path: &Path, offset: u32, new_name: &str) -> Result<FileEdits, String> {
        ide::Ide(self).rename(path, offset, new_name)
    }
    fn prepare_rename(&mut self, path: &Path, offset: u32) -> Option<Span> {
        ide::Ide(self).prepare_rename(path, offset)
    }
    fn completions(&mut self, path: &Path, offset: u32) -> Vec<Completion> {
        ide::Ide(self).completions(path, offset)
    }
    fn import_completions(&mut self, path: &Path, offset: u32) -> Option<Vec<ImportCompletion>> {
        fixes::FixCx(self).import_completions(path, offset)
    }
    fn organize_imports(&mut self, path: &Path) -> Option<Vec<(Span, String)>> {
        fixes::FixCx(self).organize_imports(path)
    }
    fn signature_help(&mut self, path: &Path, offset: u32) -> Option<SignatureHelp> {
        ide::Ide(self).signature_help(path, offset)
    }
}

impl IdeEngine for Engine {
    fn hover(&self, path: &Path, offset: u32) -> Option<Hover> {
        self.session(View::Editor).hover(path, offset)
    }
    fn definition(&self, path: &Path, offset: u32) -> Option<Location> {
        self.session(View::Editor).definition(path, offset)
    }
    fn format(&self, path: &Path, view: View) -> Option<String> {
        self.session(view).format(path)
    }
    fn code_actions(&self, path: &Path, span: Span) -> Vec<Fix> {
        self.session(View::Editor).code_actions(path, span)
    }
    fn inlay_hints(&self, path: &Path, span: Span) -> Vec<InlayHint> {
        self.session(View::Editor).inlay_hints(path, span)
    }
    fn workspace_symbols(&self, query: &str) -> Vec<WorkspaceSymbol> {
        self.session(View::Editor).workspace_symbols(query)
    }
    fn implementations(&self, path: &Path, offset: u32) -> Vec<Location> {
        self.session(View::Editor).implementations(path, offset)
    }
    fn highlights(&self, path: &Path, offset: u32) -> Vec<(Span, bool)> {
        self.session(View::Editor).highlights(path, offset)
    }
    fn folding_ranges(&self, path: &Path) -> Vec<(Span, FoldKind)> {
        self.session(View::Editor).folding_ranges(path)
    }
    fn selection_ranges(&self, path: &Path, offsets: &[u32]) -> Vec<Vec<Span>> {
        self.session(View::Editor).selection_ranges(path, offsets)
    }
    fn semantic_tokens(&self, path: &Path) -> Vec<SemanticToken> {
        self.session(View::Editor).semantic_tokens(path)
    }
    fn document_symbols(&self, path: &Path) -> Vec<DocumentSymbol> {
        self.session(View::Editor).document_symbols(path)
    }
    fn references(&self, path: &Path, offset: u32, with_declaration: bool) -> Vec<Location> {
        self.session(View::Editor).references(path, offset, with_declaration)
    }
    fn rename(&self, path: &Path, offset: u32, new_name: &str) -> Result<FileEdits, String> {
        self.session(View::Editor).rename(path, offset, new_name)
    }
    fn completions(&self, path: &Path, offset: u32) -> Vec<Completion> {
        self.session(View::Editor).completions(path, offset)
    }
    fn signature_help(&self, path: &Path, offset: u32) -> Option<SignatureHelp> {
        self.session(View::Editor).signature_help(path, offset)
    }
}
