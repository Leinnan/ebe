//! Environment reads used to validate cached semantic analysis and object code.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::scope::{HeadKey, ImplId};
use crate::{DefId, Env, FileId};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) enum Read {
    FilePackage(FileId),
    Definitions(FileId),
    Import(FileId, String),
    Type(String, String),
    Value(String, String),
    PackageExists(String),
    /// The name the project's own sources may give their root package (`use imgui::sys;`).
    SelfName,
    ScopeExists(String),
    Scope(String),
    Scopes,
    Interface(String),
    Adt(DefId),
    Function(DefId),
    Constant(DefId),
    Static(DefId),
    Method(DefId, String),
    PrimitiveMethod(String, String),
    Trait(DefId),
    Impl(ImplId),
    /// The impls of a trait for types with one head, as code of one owner sees them.
    Impls(DefId, HeadKey, String),
    /// The impls a file writes.
    FileImpls(FileId),
    /// The traits a file can call the methods of that declare a method of this name.
    MethodTraits(FileId, String),
    ConstTraits(FileId, String),
    /// A type alias.
    Alias(DefId),
    /// Whether a definition is `#[deprecated]`, and its note.
    Deprecated(DefId),
    /// Whether a definition is `pub`.
    Visibility(DefId),
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Interface {
    File(FileId),
    FileMeta(FileId),
    FileTraits(FileId),
    Package(String),
    PackageList,
    GlobalImpls,
}

impl Read {
    /// These results are covered by a coarse fingerprint so unchanged snapshots validate
    /// in O(1). When that fingerprint changes, `Group::matches` falls back to evaluating
    /// the individual reads.
    fn interface(&self) -> Option<Interface> {
        match self {
            Self::Type(pkg, _)
            | Self::Value(pkg, _)
            | Self::ScopeExists(pkg)
            | Self::Interface(pkg) => Some(Interface::Package(pkg.clone())),
            Self::Adt(id)
            | Self::Function(id)
            | Self::Constant(id)
            | Self::Static(id)
            | Self::Method(id, _)
            | Self::Trait(id)
            | Self::Alias(id)
            | Self::Deprecated(id)
            | Self::Visibility(id) => Some(Interface::File(id.file)),
            Self::Impl(id) => Some(Interface::File(id.file)),
            Self::FileImpls(file) => Some(Interface::File(*file)),
            Self::PrimitiveMethod(..) => Some(Interface::Package(crate::scope::CORE.to_string())),
            Self::FilePackage(file) | Self::Definitions(file) | Self::Import(file, _) => {
                Some(Interface::FileMeta(*file))
            }
            Self::PackageExists(_) | Self::SelfName => Some(Interface::PackageList),
            Self::Impls(..) => Some(Interface::GlobalImpls),
            Self::MethodTraits(file, _) | Self::ConstTraits(file, _) => {
                Some(Interface::FileTraits(*file))
            }
            Self::Scope(_) | Self::Scopes => None,
        }
    }
}

thread_local! {
    static READS: RefCell<Option<HashSet<Read>>> = const { RefCell::new(None) };
    static READ_BYTES: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn read(key: impl FnOnce() -> Read) {
    READS.with_borrow_mut(|reads| {
        if let Some(reads) = reads {
            reads.insert(key());
        }
    });
}

/// What a part of the work asked of the environment, to be said again when its result is
/// taken from [Env::memo] instead.
pub struct Reads(Vec<Read>);

impl Reads {
    /// Does `work`, noting what it asks. A recording around it hears of it too.
    pub fn noted<T>(work: impl FnOnce() -> T) -> (T, Reads) {
        let outer = READS.replace(Some(HashSet::new()));
        let output = work();
        let mine: Vec<Read> = READS.replace(outer).unwrap_or_default().into_iter().collect();
        let reads = Reads(mine);
        reads.again();
        (output, reads)
    }

    pub fn again(&self) {
        READS.with_borrow_mut(|reads| {
            if let Some(reads) = reads {
                reads.extend(self.0.iter().cloned());
            }
        });
    }
}

/// A recorded set of queries and the digest of their results, including absent entries.
#[derive(Debug, Serialize, Deserialize)]
pub struct Dependencies {
    groups: Vec<Group>,
    digest: [u8; 32],
    #[serde(skip)]
    verified: AtomicU64,
}

/// Validate a group at once when its package's interface is unchanged. If the interface
/// changed, compare the specific answers so an unrelated edit can still reuse the result.
#[derive(Debug, Serialize, Deserialize)]
struct Group {
    interface: Option<(Interface, Option<[u8; 32]>)>,
    reads: Vec<Read>,
    digest: [u8; 32],
}

impl Group {
    fn matches(&self, env: &Env) -> bool {
        self.interface.as_ref().is_some_and(|(key, expected)| env.interface(key) == *expected)
            || Self::evaluate(&self.reads, env) == self.digest
    }

    fn evaluate(reads: &[Read], env: &Env) -> [u8; 32] {
        let mut hash = blake3::Hasher::new();
        READ_BYTES.with_borrow_mut(|bytes| {
            bytes.clear();
            for read in reads {
                if matches!(read, Read::Scope(_) | Read::Scopes) {
                    // A whole scope can be large. Stream it instead of retaining a copy.
                    hash.update(bytes);
                    bytes.clear();
                    env.write_read(read, &mut hash);
                } else {
                    env.write_read(read, bytes);
                    if bytes.len() >= 16 * 1024 {
                        hash.update(bytes);
                        bytes.clear();
                    }
                }
            }
            hash.update(bytes);
            if bytes.capacity() > 64 * 1024 {
                *bytes = Vec::new();
            }
        });
        *hash.finalize().as_bytes()
    }
}

impl Dependencies {
    /// Record on the calling worker. The guard also clears the recorder during unwinding.
    pub fn record<T>(env: &Env, work: impl FnOnce() -> T) -> (T, Self) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                READS.take();
            }
        }

        READS.with_borrow_mut(|reads| {
            assert!(reads.is_none(), "nested environment recording");
            *reads = Some(HashSet::new());
        });
        let reset = Reset;
        let output = work();
        let reads = READS.take().expect("active recorder");
        drop(reset);
        let mut grouped = BTreeMap::<_, Vec<_>>::new();
        for read in reads {
            grouped.entry(read.interface()).or_default().push(read);
        }
        let mut hash = blake3::Hasher::new();
        let groups = grouped
            .into_iter()
            .map(|(interface, mut reads)| {
                reads.sort_unstable();
                let digest = Group::evaluate(&reads, env);
                hash.update(&digest);
                let interface = interface.map(|key| {
                    let value = env.interface(&key);
                    (key, value)
                });
                Group { interface, reads, digest }
            })
            .collect();
        let deps = Self {
            groups,
            digest: *hash.finalize().as_bytes(),
            verified: AtomicU64::new(env.revision()),
        };
        (output, deps)
    }

    pub fn matches(&self, env: &Env) -> bool {
        let revision = env.revision();
        if self.verified.load(Ordering::Relaxed) == revision {
            return true;
        }
        if !self.groups.iter().all(|group| group.matches(env)) {
            return false;
        }
        self.verified.store(revision, Ordering::Relaxed);
        true
    }

    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffering_keeps_the_dependency_digest() {
        let env = Env::new(["present".to_string()].into());
        let reads = [
            Read::PackageExists("present".into()),
            Read::PackageExists("absent".into()),
            Read::Scopes,
            Read::Type("present".into(), "Missing".into()),
        ];
        let mut streamed = blake3::Hasher::new();
        for read in &reads {
            env.write_read(read, &mut streamed);
        }
        assert_eq!(Group::evaluate(&reads, &env), *streamed.finalize().as_bytes());
    }
}
