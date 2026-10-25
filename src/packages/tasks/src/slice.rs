//! A slice: one closure a task hands a lane. It lives on its task's record,
//! not in the registry: it has no policy of its own (its family, deadline,
//! pause and Perform policy are its task's), and nothing outside the task
//! names it, so it only carries what the monitor shows of it
//! (`192-Task System.md`).

use crate::Lane;
use crate::info::as_ms;
use crate::sync::{AtomicBool, Ordering};
use serde::Serialize;
use std::any::Any;
use std::sync::OnceLock;
use utils::{Result, internal_error};
use web_time::Instant;

/// A lane's scope as the lane stores it, its resource type erased; see
/// `Tasks::set_slice_scope`.
pub(crate) type SliceScope =
    Box<dyn Fn(&mut dyn Any, &mut dyn FnMut(&mut dyn Any) -> SliceEnd) -> Result<()> + Send + Sync>;

/// How a slice's work went, as its lane's scope learns it. One that panicked
/// held the lane's resource, which it may have left half-updated: the
/// scope's to rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceEnd {
    Ran,
    Panicked,
}

/// What a slice's closure is handed when its lane runs it.
pub(crate) struct SliceRun<'a> {
    /// By its handle, or with its task.
    pub cancelled: bool,
    pub resource: &'a mut dyn Any,
    pub scope: Option<&'a SliceScope>,
}

impl SliceRun<'_> {
    /// Runs `work` on the resource, inside the lane's scope if it has one.
    pub fn scoped<T>(self, work: impl FnOnce(&mut dyn Any) -> (Result<T>, SliceEnd)) -> Result<T> {
        let Some(scope) = self.scope else {
            return work(self.resource).0;
        };
        let mut work = Some(work);
        let mut output = None;
        let scoped = scope(self.resource, &mut |resource| match work.take() {
            Some(work) => {
                let (result, end) = work(resource);
                output = Some(result);
                end
            }
            // Run twice by the scope: the slice already did its work.
            None => SliceEnd::Ran,
        });
        match (scoped, output) {
            (Err(error), _) => Err(error),
            (Ok(()), Some(output)) => output,
            (Ok(()), None) => Err(internal_error!(
                "a lane's slice scope returned without running its slice"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum SliceState {
    Queued,
    Running { waited_for_lane_ms: u64 },
}

#[derive(Debug)]
pub(crate) struct Slice {
    /// Its rank among the slices its task started, from 1: what orders the
    /// slices of one task on a lane.
    pub number: u64,
    pub lane: Lane,
    /// Set when its handle is dropped before it answered. Its task's own
    /// cancellation is read off the task.
    cancelled: AtomicBool,
    queued_at: Instant,
    started_at: OnceLock<Instant>,
}

/// A slice its task still waits on, for the monitor. A slice leaves its task
/// once it ran.
#[derive(Clone, Debug, Serialize)]
pub struct SliceInfo {
    pub number: u64,
    pub lane: Lane,
    pub state: SliceState,
    pub age_ms: u64,
}

impl Slice {
    pub fn new(number: u64, lane: Lane, now: Instant) -> Self {
        Self {
            number,
            lane,
            cancelled: AtomicBool::new(false),
            queued_at: now,
            started_at: OnceLock::new(),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn began(&self, now: Instant) {
        let _ = self.started_at.set(now);
    }

    pub fn snapshot(&self, now: Instant) -> SliceInfo {
        SliceInfo {
            number: self.number,
            lane: self.lane,
            state: match self.started_at.get() {
                Some(started_at) => SliceState::Running {
                    waited_for_lane_ms: as_ms(started_at.saturating_duration_since(self.queued_at)),
                },
                None => SliceState::Queued,
            },
            age_ms: as_ms(now.saturating_duration_since(self.queued_at)),
        }
    }
}
