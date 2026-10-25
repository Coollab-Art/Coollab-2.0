use crate::ProgressInfo;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use utils::lock;

/// How far a task is, written by the task and read by whoever shows it.
/// Atomic, so a sync chunk on a worker advances it without a lock.
#[derive(Debug, Default)]
pub struct Progress {
    /// Bumped by every change: what a reader looks at to tell whether
    /// anything changed since it last read.
    revision: AtomicU64,
    done: AtomicU64,
    /// `0` while unknown: the task is indeterminate.
    total: AtomicU64,
    /// One line on what is happening now: "frame 12/300", "encoding".
    status: Mutex<String>,
}

impl Progress {
    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.changed();
    }

    pub fn set_done(&self, done: u64) {
        self.done.store(done, Ordering::Relaxed);
        self.changed();
    }

    pub fn advance(&self, by: u64) {
        self.done.fetch_add(by, Ordering::Relaxed);
        self.changed();
    }

    pub fn set_status(&self, status: impl Into<String>) {
        *lock(&self.status) = status.into();
        self.changed();
    }

    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// `None` while indeterminate.
    pub fn total(&self) -> Option<u64> {
        match self.total.load(Ordering::Relaxed) {
            0 => None,
            total => Some(total),
        }
    }

    /// `done / total`, clamped to 1; `None` while indeterminate.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total()?;
        Some((self.done() as f64 / total as f64).min(1.0) as f32)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> ProgressInfo {
        ProgressInfo {
            revision: self.revision(),
            done: self.done(),
            total: self.total(),
            status: lock(&self.status).clone(),
        }
    }

    // After the change it counts, so a reader that sees the new revision
    // reads the new value too.
    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }
}
