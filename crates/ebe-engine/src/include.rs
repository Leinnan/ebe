//! Files that `include_str` and `include_bytes` put in a program.
//!
//! The checker asks for a file by the path written in the call; this module finds it next to
//! the file being checked, hashes it, and remembers the hash with the file's stamp. A checked
//! file remembers the files it included and their hashes, and is checked again when one of
//! them changes; a disk scan looks at every file included so far, so an edit to one is a
//! change of the workspace although it is no source file. The contents never go into the
//! cache: the code generator asks for them by hash, and they are read again then.
//!
//! Where a file was found never goes into the cache either. A checked file is shared by
//! every project that holds the same source (and by a copy of a project), so it keeps the
//! path as written, which is resolved again beside the file that is being checked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ebe_cache::{FileStamp, Hash};
use serde::{Deserialize, Serialize};

use crate::workspace;

/// A file one checked file included, and the hash of its contents then; no hash when it
/// could not be read, so that making it is noticed too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Included {
    /// The path in the `include_str` or `include_bytes` call.
    pub written: String,
    /// Where that is for the file that was checked. A record read from the cache has none
    /// until [`Includes::found_again`] fills it in.
    #[serde(skip)]
    pub path: PathBuf,
    pub hash: Option<Hash>,
}

#[derive(Clone)]
struct Entry {
    stamp: Option<FileStamp>,
    /// What is known of the contents when the file had this stamp.
    contents: Result<(Hash, u64, bool), Problem>,
}

/// Why a file could not be included.
#[derive(Clone)]
enum Problem {
    Missing,
    Directory(String),
    Unreadable(String),
}

impl Problem {
    /// The diagnostic. It shows the path as written, never where it is on this machine:
    /// see the module documentation.
    fn message(self, written: &str) -> String {
        match self {
            Problem::Missing => format!("cannot find `{written}` to include"),
            Problem::Directory(e) => {
                format!("`{written}` is a directory; only a file can be included ({e})")
            }
            Problem::Unreadable(e) => format!("cannot read `{written}` to include: {e}"),
        }
    }
}

/// What is known about every file included so far, shared by the engine's sessions and the
/// threads that check files.
#[derive(Default)]
pub(crate) struct Includes {
    files: Mutex<HashMap<PathBuf, Entry>>,
}

impl Includes {
    /// Parent directories of every file included so far, for file-system watching.
    pub fn dirs(&self) -> Vec<PathBuf> {
        let files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        files.keys().filter_map(|p| p.parent().map(Path::to_path_buf)).collect()
    }

    /// Find the file `written` names, relative to the directory of `from`, for the checker.
    pub fn read(
        &self,
        from: &Path,
        written: &str,
    ) -> (Included, Result<ebe_sema::IncludeFile, String>) {
        let path = resolve(from, written);
        let entry = self.entry(&path, true);
        let contents = entry.contents.map_err(|problem| problem.message(written));
        let included = Included {
            written: written.to_string(),
            path: path.clone(),
            hash: contents.as_ref().ok().map(|c| c.0),
        };
        let file = contents.map(|(hash, len, utf8)| ebe_sema::IncludeFile {
            hash,
            len,
            utf8,
            path: path.to_string_lossy().into_owned(),
        });
        (included, file)
    }

    /// For a checked file read from the cache: find its files beside `from`, the file being
    /// checked now, and say whether they hold what they held then.
    pub fn found_again(&self, from: &Path, files: &mut [Included]) -> bool {
        for file in files.iter_mut() {
            file.path = resolve(from, &file.written);
        }
        self.unchanged(files)
    }

    /// Whether every file of a checked file is as it was when the file was checked. A file
    /// seen before is not looked at again: a disk scan does that.
    pub fn unchanged(&self, files: &[Included]) -> bool {
        files.iter().all(|file| {
            let entry = self.entry(&file.path, false);
            entry.contents.as_ref().ok().map(|c| c.0) == file.hash
        })
    }

    /// Look at every file included so far. Returns whether one of them changed.
    pub fn rescan(&self) -> bool {
        let paths: Vec<(PathBuf, Option<FileStamp>)> = {
            let files = self.files.lock().unwrap_or_else(|e| e.into_inner());
            files.iter().map(|(path, entry)| (path.clone(), entry.stamp)).collect()
        };
        let mut changed = false;
        for (path, stamp) in paths {
            if workspace::file_stamp(&path).ok() != stamp {
                self.entry(&path, true);
                changed = true;
            }
        }
        changed
    }

    /// The contents of a file, which must still hash to `hash`.
    pub fn bytes(path: &Path, hash: &Hash) -> Result<Arc<[u8]>, String> {
        let bytes =
            std::fs::read(path).map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
        if ebe_cache::hash(&bytes) != *hash {
            return Err(format!(
                "`{}` changed while the program was built; build again",
                path.display()
            ));
        }
        Ok(bytes.into())
    }

    /// What is known about a file, read again when `fresh` and its stamp changed, or when
    /// it was never read.
    fn entry(&self, path: &Path, fresh: bool) -> Entry {
        if !fresh
            && let Some(entry) = self.files.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        {
            return entry.clone();
        }
        let stamp = workspace::file_stamp(path).ok();
        if let Some(entry) = self.files.lock().unwrap_or_else(|e| e.into_inner()).get(path)
            && entry.stamp.is_some()
            && entry.stamp == stamp
        {
            return entry.clone();
        }
        let contents = match std::fs::read(path) {
            Ok(bytes) => Ok((
                ebe_cache::hash(&bytes),
                bytes.len() as u64,
                std::str::from_utf8(&bytes).is_ok(),
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Problem::Missing),
            Err(e) if path.is_dir() => Err(Problem::Directory(e.to_string())),
            Err(e) => Err(Problem::Unreadable(e.to_string())),
        };
        // the stamp read before the contents: a write in between is seen by the next scan
        let entry = Entry { stamp, contents };
        self.files
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_path_buf(), entry.clone());
        entry
    }
}

/// `written` relative to the directory of the file `from`, without `.` and `..` steps.
fn resolve(from: &Path, written: &str) -> PathBuf {
    let written = Path::new(written);
    let joined = if written.is_absolute() {
        written.to_path_buf()
    } else {
        from.parent().unwrap_or(Path::new("")).join(written)
    };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Hands the code generator the contents of the included files of a build, and of what
/// the build itself puts in the program (the icon `core::app` gives).
pub(crate) struct IncludedFiles {
    pub paths: HashMap<Hash, PathBuf>,
    pub made: HashMap<Hash, Arc<[u8]>>,
}

impl ebe_codegen::Included for IncludedFiles {
    fn bytes(&self, hash: &[u8; 32]) -> Result<Arc<[u8]>, String> {
        if let Some(bytes) = self.made.get(hash) {
            return Ok(bytes.clone());
        }
        let path = self
            .paths
            .get(hash)
            .ok_or("internal error: an included file is not known to the build")?;
        Includes::bytes(path, hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_relative_to_the_including_file() {
        let from = Path::new("/p/src/game/main.ebe");
        assert_eq!(resolve(from, "icon.png"), Path::new("/p/src/game/icon.png"));
        assert_eq!(resolve(from, "../../assets/./icon.png"), Path::new("/p/assets/icon.png"));
        #[cfg(unix)]
        assert_eq!(resolve(from, "/abs/x.bin"), Path::new("/abs/x.bin"));
    }
}
