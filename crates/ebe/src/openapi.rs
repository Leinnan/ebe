//! `ebe openapi`: emit, diff, and validate OpenAPI 3.1 specifications directly from the compiler.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};
use ebe_engine::Engine;

#[derive(Clone, Copy, ValueEnum)]
pub enum SpecFormat {
    Json,
    Yaml,
}

#[derive(Subcommand)]
pub enum OpenApiCommand {
    /// Emit an OpenAPI 3.1.0 specification from an Ebe `api` contract
    Emit {
        /// Name of the `api` contract (optional when the project declares exactly one)
        api: Option<String>,
        /// Output format (`json` or `yaml`)
        #[arg(long, value_enum, default_value = "json")]
        format: SpecFormat,
        /// Write the specification to a file instead of standard output
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Compare a baseline OpenAPI spec against another spec file or an Ebe `api` contract
    Diff {
        /// Baseline OpenAPI 3.1 JSON/YAML file
        baseline: PathBuf,
        /// Candidate OpenAPI JSON/YAML file or Ebe `api` contract name
        candidate: String,
    },
    /// Validate an OpenAPI 3.1 JSON or YAML specification file
    Validate {
        /// Path to the OpenAPI specification file
        spec: PathBuf,
    },
}

pub fn run(action: OpenApiCommand) -> Result<ExitCode, String> {
    match action {
        OpenApiCommand::Validate { spec } => {
            let src = std::fs::read_to_string(&spec)
                .map_err(|e| format!("could not read `{}`: {e}", spec.display()))?;
            let parsed = ebe_openapi::parse_openapi(&src).map_err(|e| {
                format!("{}: {} (byte {}..{})", spec.display(), e.message, e.span.0, e.span.1)
            })?;
            for w in &parsed.warnings {
                eprintln!("warning: {}: {}", spec.display(), w.message);
            }
            println!(
                "valid OpenAPI {} specification `{}` ({} schemas, {} operations)",
                parsed.doc.openapi,
                parsed.doc.info.title,
                parsed.doc.schemas.len(),
                parsed.doc.operations.len()
            );
            Ok(ExitCode::SUCCESS)
        }
        OpenApiCommand::Emit { api, format, out } => {
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let root = ebe_engine::find_root(&cwd)
                .ok_or_else(|| "not inside an Ebe project (no `ebe.toml` found)".to_string())?;
            let engine = Engine::open(&root)?;
            let mut session = engine.session(ebe_engine::View::Disk);
            let text = session.emit_openapi(api.as_deref(), matches!(format, SpecFormat::Yaml))?;
            match out {
                Some(path) => {
                    std::fs::write(&path, text)
                        .map_err(|e| format!("could not write `{}`: {e}", path.display()))?;
                }
                None => print!("{text}"),
            }
            Ok(ExitCode::SUCCESS)
        }
        OpenApiCommand::Diff { baseline, candidate } => {
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let report = if let Some(root) = ebe_engine::find_root(&cwd) {
                let engine = Engine::open(&root)?;
                let mut session = engine.session(ebe_engine::View::Disk);
                session.diff_openapi(&baseline, &candidate)?
            } else {
                let old_src = std::fs::read_to_string(&baseline)
                    .map_err(|e| format!("could not read `{}`: {e}", baseline.display()))?;
                let new_src = std::fs::read_to_string(&candidate)
                    .map_err(|e| format!("could not read `{candidate}`: {e}"))?;
                let old_doc = ebe_openapi::parse_openapi(&old_src)
                    .map_err(|e| e.message)?
                    .doc;
                let new_doc = ebe_openapi::parse_openapi(&new_src)
                    .map_err(|e| e.message)?
                    .doc;
                ebe_openapi::diff_docs(&old_doc, &new_doc)
            };
            if report.changes.is_empty() {
                println!("No API changes detected.");
                return Ok(ExitCode::SUCCESS);
            }
            for ch in &report.changes {
                let tag = match ch.kind {
                    ebe_openapi::ChangeKind::Breaking => "BREAKING",
                    ebe_openapi::ChangeKind::Compatible => "compatible",
                };
                println!("[{tag}] {}: {}", ch.path, ch.message);
            }
            Ok(if report.has_breaking() { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
    }
}
