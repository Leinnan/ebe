//! Compile-time OpenAPI 3.1 type provider: loads `.openapi.json` / `.openapi.yaml` specs,
//! lowers them into virtual Ebe `schema`/`api` source + `SourceMap`, and caches results in `redb`.

use std::path::{Path, PathBuf};

use ebe_cache::{Cache, Entry, Fingerprint, Hash, Stage};
use ebe_openapi::{SourceMap, SynthesizedEbe, lower_to_ebe, parse_openapi};

pub struct LoadedSpec {
    pub spec_path: PathBuf,
    pub spec_hash: Hash,
    pub synthesized: SynthesizedEbe,
    pub pending_entry: Option<Entry>,
}

/// Load, parse, and lower an OpenAPI 3.1 spec file, reusing the `Stage::OpenApi` cache when unchanged.
pub fn load_spec(cache: &Cache, spec_path: &Path, api_name: &str) -> Result<LoadedSpec, String> {
    let bytes = std::fs::read(spec_path)
        .map_err(|e| format!("could not read OpenAPI specification `{}`: {e}", spec_path.display()))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("OpenAPI specification `{}` is not valid UTF-8", spec_path.display()))?;
    let spec_hash = *blake3::hash(text.as_bytes()).as_bytes();

    let mut fp = Fingerprint::new("openapi-v1");
    fp.hash(&spec_hash).str(api_name);
    let key = spec_path.to_string_lossy().into_owned();
    let fingerprint = fp.finish();

    if let Some(cached) = cache.get_if(Stage::OpenApi, &key, fingerprint, |payload| {
        postcard::from_bytes::<SynthesizedEbe>(payload).ok()
    }) {
        return Ok(LoadedSpec {
            spec_path: spec_path.to_path_buf(),
            spec_hash,
            synthesized: cached,
            pending_entry: None,
        });
    }

    let parsed = parse_openapi(&text).map_err(|e| {
        format!("invalid OpenAPI specification `{}`: {}", spec_path.display(), e.message)
    })?;
    let synthesized = lower_to_ebe(&parsed.doc, api_name);
    let payload = postcard::to_stdvec(&synthesized).unwrap_or_default();
    let pending_entry = Some(Entry { stage: Stage::OpenApi, key, fingerprint, payload });

    Ok(LoadedSpec {
        spec_path: spec_path.to_path_buf(),
        spec_hash,
        synthesized,
        pending_entry,
    })
}

/// Resolve an OpenAPI path relative to the directory of a source file (or project root).
pub fn resolve_spec_path(base_file_or_dir: &Path, written: &str, is_dir: bool) -> PathBuf {
    let p = Path::new(written);
    let raw = if p.is_absolute() {
        p.to_path_buf()
    } else if is_dir {
        base_file_or_dir.join(p)
    } else {
        base_file_or_dir.parent().unwrap_or(base_file_or_dir).join(p)
    };
    dunce::canonicalize(&raw).unwrap_or(raw)
}

/// Deterministic virtual package name for a file-level `openapi <alias> from "<path>";`.
pub fn virtual_pkg_name(alias: &str, spec_path: &Path) -> String {
    let h = blake3::hash(spec_path.to_string_lossy().as_bytes());
    let hex = &h.to_hex()[..8];
    format!("__openapi_{alias}_{hex}")
}

/// Origin of a synthesized OpenAPI file for LSP go-to-definition.
#[derive(Debug, Clone)]
pub struct OpenApiOrigin {
    pub spec_path: PathBuf,
    pub source_map: SourceMap,
}
