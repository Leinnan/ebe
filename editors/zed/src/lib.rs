//! Zed extension for Ebe. It registers the language and starts `ebe lsp`, a thin bridge to
//! the per-workspace Ebe daemon, which does all the real work.

use zed_extension_api as zed;

struct EbeExtension;

impl zed::Extension for EbeExtension {
    fn new() -> Self {
        EbeExtension
    }

    fn language_server_command(
        &mut self,
        _language_server_id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::Command> {
        let command = worktree.which("ebe").ok_or_else(|| {
            "the `ebe` executable was not found on PATH; build it with `cargo install --path crates/ebe`"
                .to_string()
        })?;
        Ok(zed::Command { command, args: vec!["lsp".to_string()], env: worktree.shell_env() })
    }
}

zed::register_extension!(EbeExtension);
