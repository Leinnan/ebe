//! What a build is doing right now, for whoever shows it while the build runs.
//!
//! A build writes its stage and how far it is into a [`Progress`]; the daemon (or the
//! command line, for a build in its own process) reads a [`Snapshot`] of it now and then.
//! Writing is a few atomic operations, so that the threads doing the work are not slowed
//! down by being watched, and nothing is sent anywhere from them.

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// The part of a build that is running.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Nothing has started yet.
    #[default]
    Idle,
    /// Looking for changed files and manifests.
    Scan,
    Parse,
    /// Checking, and lowering to MIR.
    Check,
    /// The C sources and Rust libraries of native packages.
    Native,
    /// Finding what the program consists of and what has to be compiled.
    Plan,
    Codegen,
    Link,
}

impl Stage {
    const ALL: [Stage; 8] = [
        Stage::Idle,
        Stage::Scan,
        Stage::Parse,
        Stage::Check,
        Stage::Native,
        Stage::Plan,
        Stage::Codegen,
        Stage::Link,
    ];

    fn from_index(index: u8) -> Stage {
        Self::ALL.get(index as usize).copied().unwrap_or_default()
    }
}

/// A build's progress at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub stage: Stage,
    /// How many of the stage's `total` pieces of work are done.
    pub done: u32,
    /// The pieces of work in the stage (files, objects), or 0 when it is not counted.
    pub total: u32,
    /// What is being worked on: a file, a package, a program.
    pub detail: String,
    /// The request waits for another build to finish, and this is that build's progress.
    pub queued: bool,
}

#[derive(Default)]
struct Inner {
    stage: AtomicU8,
    done: AtomicU32,
    total: AtomicU32,
    /// Goes up with every change, so that a reader can tell whether there is news.
    version: AtomicU64,
    detail: Mutex<String>,
    /// The build this one waits for, while it does.
    following: Mutex<Option<Active>>,
}

/// The progress of one build. Clones share it.
#[derive(Clone, Default)]
pub struct Progress(Arc<Inner>);

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    /// A stage starts, with `total` pieces of work (0 when they are not counted).
    pub fn begin(&self, stage: Stage, total: usize) {
        self.0.done.store(0, Ordering::Relaxed);
        self.0.total.store(u32::try_from(total).unwrap_or(u32::MAX), Ordering::Relaxed);
        self.0.stage.store(stage as u8, Ordering::Relaxed);
        self.0.detail.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.changed();
    }

    /// One piece of the stage's work is done.
    pub fn tick(&self) {
        self.0.done.fetch_add(1, Ordering::Relaxed);
        self.changed();
    }

    /// What is being worked on now.
    pub fn detail(&self, detail: &str) {
        let mut current = self.0.detail.lock().unwrap_or_else(|e| e.into_inner());
        current.clear();
        current.push_str(detail);
        drop(current);
        self.changed();
    }

    fn changed(&self) {
        self.0.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Show the progress of the build in `active` as this one's, until `unfollow`: what a
    /// request does while it waits for that build.
    pub(crate) fn follow(&self, active: &Active) {
        *self.0.following.lock().unwrap_or_else(|e| e.into_inner()) = Some(active.clone());
        self.changed();
    }

    pub(crate) fn unfollow(&self) {
        *self.0.following.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.changed();
    }

    fn followed(&self) -> Option<Progress> {
        let following = self.0.following.lock().unwrap_or_else(|e| e.into_inner());
        following.as_ref().and_then(Active::current)
    }

    /// A number that is different after every change, for a reader that only wants news.
    pub fn version(&self) -> u64 {
        let own = self.0.version.load(Ordering::Relaxed);
        match self.followed() {
            Some(other) => own.wrapping_add(other.0.version.load(Ordering::Relaxed)),
            None => own,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        if let Some(other) = self.followed() {
            return Snapshot { queued: true, ..other.own_snapshot() };
        }
        let queued = self.0.following.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        Snapshot { queued, ..self.own_snapshot() }
    }

    fn own_snapshot(&self) -> Snapshot {
        Snapshot {
            stage: Stage::from_index(self.0.stage.load(Ordering::Relaxed)),
            done: self.0.done.load(Ordering::Relaxed),
            total: self.0.total.load(Ordering::Relaxed),
            detail: self.0.detail.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            queued: false,
        }
    }
}

/// The progress of the build that holds an engine's build lock, for the requests that wait
/// for it.
#[derive(Clone, Default)]
pub(crate) struct Active(Arc<Mutex<Option<Progress>>>);

impl Active {
    fn current(&self) -> Option<Progress> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// `progress` is the running build's, until the returned guard is dropped.
    pub(crate) fn occupy(&self, progress: &Progress) -> Occupied {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(progress.clone());
        Occupied(self.clone())
    }
}

pub(crate) struct Occupied(Active);

impl Drop for Occupied {
    fn drop(&mut self) {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_counts_its_work() {
        let progress = Progress::new();
        assert_eq!(progress.snapshot(), Snapshot::default());
        let before = progress.version();
        progress.begin(Stage::Codegen, 3);
        progress.detail("app");
        progress.tick();
        progress.tick();
        assert_ne!(progress.version(), before);
        assert_eq!(
            progress.snapshot(),
            Snapshot {
                stage: Stage::Codegen,
                done: 2,
                total: 3,
                detail: "app".into(),
                queued: false
            }
        );
        // the next stage starts from nothing
        progress.begin(Stage::Link, 0);
        assert_eq!(progress.snapshot(), Snapshot { stage: Stage::Link, ..Snapshot::default() });
    }

    #[test]
    fn a_waiting_request_shows_the_running_build() {
        let active = Active::default();
        let running = Progress::new();
        let waiting = Progress::new();
        let occupied = active.occupy(&running);
        running.begin(Stage::Native, 250);
        waiting.follow(&active);
        let before = waiting.version();
        running.tick();
        // news of the running build is news for the one that waits
        assert_ne!(waiting.version(), before);
        assert_eq!(
            waiting.snapshot(),
            Snapshot {
                stage: Stage::Native,
                done: 1,
                total: 250,
                detail: String::new(),
                queued: true
            }
        );
        // between that build and this one's turn there is only the waiting to show
        drop(occupied);
        assert_eq!(waiting.snapshot(), Snapshot { queued: true, ..Snapshot::default() });
        waiting.unfollow();
        waiting.begin(Stage::Scan, 0);
        assert_eq!(waiting.snapshot(), Snapshot { stage: Stage::Scan, ..Snapshot::default() });
    }

    #[test]
    fn stages_keep_their_numbers() {
        for (index, stage) in Stage::ALL.iter().enumerate() {
            assert_eq!(*stage as usize, index);
            assert_eq!(Stage::from_index(index as u8), *stage);
        }
    }
}
