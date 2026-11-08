//! Slow work an op hands off: reading a file, decoding an image, parsing a
//! font. An op that waits returns a [`Job`] - a pure function of its inputs,
//! run off the pull - instead of its outputs, and the runtime runs it
//! through the [`Spawn`] its app gave it: the editor's runs it as a task, the
//! [`InlineSpawn`] at once, where there are no threads (a browser) or nothing
//! to wait for (the tests, a warm-up). See `228-Async Ops as Jobs.md`.

use crate::graph::Data;
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use utils::{Result, internal_error, lock};

/// Work an op hands off instead of doing it inside the pull: a pure function
/// of the op's inputs, which become its outputs. It reads no GPU object and
/// makes none: what it returns is CPU data.
pub struct Job {
    /// What the job is, for whoever lists it: the op's label.
    pub name: String,
    pub lane: JobLane,
    pub run: Box<dyn FnOnce() -> Result<Vec<Data>> + Send>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Job")
            .field("name", &self.name)
            .field("lane", &self.lane)
            .finish_non_exhaustive()
    }
}

/// What a job waits on, which says where a spawner runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobLane {
    /// The OS: a file read.
    Io,
    /// Computation: a decode, a parse.
    Cpu,
}

/// Runs the jobs a runtime's ops hand off. The runtime never depends on a
/// scheduler: its app implements this with its own (`192-Task System.md`).
pub trait Spawn: Send + Sync + std::fmt::Debug {
    /// Starts `job`, and returns what its result arrives through. Dropping
    /// every clone of the handle says nobody wants the job any more.
    fn spawn(&self, job: Job) -> JobHandle;
}

/// Runs a job at once, on the calling thread: the default, for the tests, the
/// warm-up and a build without threads.
#[derive(Debug, Default, Clone, Copy)]
pub struct InlineSpawn;

impl Spawn for InlineSpawn {
    fn spawn(&self, job: Job) -> JobHandle {
        let (handle, completer) = JobHandle::new();
        completer.complete((job.run)());
        handle
    }
}

/// A spawned job's result, once it is done. Cheap to clone: every clone
/// reads the same result, and the job is wanted while any clone lives.
#[derive(Clone)]
pub struct JobHandle {
    slot: Arc<Mutex<JobSlot>>,
    /// What keeps the job running, which its spawner gave: dropped with the
    /// last clone, it may cancel the job (the editor's task handle).
    _keeps_running: Arc<Option<Box<dyn Any + Send + Sync>>>,
}

#[derive(Default)]
struct JobSlot {
    result: Option<Result<Vec<Data>>>,
    wakers: Vec<Waker>,
}

impl std::fmt::Debug for JobHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JobHandle")
            .field("is_done", &self.is_done())
            .finish()
    }
}

impl JobHandle {
    /// A handle not done yet, and what its spawner completes it through.
    pub fn new() -> (Self, JobCompleter) {
        let slot = Arc::new(Mutex::new(JobSlot::default()));
        let handle = Self {
            slot: slot.clone(),
            _keeps_running: Arc::new(None),
        };
        (handle, JobCompleter { slot: Some(slot) })
    }

    /// The handle, keeping `keeps_running` for as long as a clone of it
    /// lives: what the spawner runs the job under.
    pub fn keeping_running(self, keeps_running: impl Any + Send + Sync) -> Self {
        Self {
            slot: self.slot,
            _keeps_running: Arc::new(Some(Box::new(keeps_running))),
        }
    }

    /// The job's result, once it is done.
    pub fn try_result(&self) -> Option<Result<Vec<Data>>> {
        lock(&self.slot).result.clone()
    }

    pub fn is_done(&self) -> bool {
        lock(&self.slot).result.is_some()
    }

    /// Ready once the job is done.
    fn poll_done(&self, context: &mut Context<'_>) -> Poll<()> {
        let mut slot = lock(&self.slot);
        if slot.result.is_some() {
            return Poll::Ready(());
        }
        if !slot.wakers.iter().any(|waker| waker.will_wake(context.waker())) {
            slot.wakers.push(context.waker().clone());
        }
        Poll::Pending
    }
}

/// The jobs an evaluation waits on: a future, ready once every one is done,
/// for a caller to await outside the runtime before evaluating again.
#[derive(Debug)]
pub struct PendingJobs(pub(crate) Vec<JobHandle>);

impl Future for PendingJobs {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        // Polls them all, so each registers the waker.
        let mut done = true;
        for job in &self.0 {
            done &= job.poll_done(context).is_ready();
        }
        if done { Poll::Ready(()) } else { Poll::Pending }
    }
}

/// Where a spawner delivers a job's result. Dropped without one, as when the
/// job is cancelled under someone still waiting, the job fails.
pub struct JobCompleter {
    /// `None` once completed.
    slot: Option<Arc<Mutex<JobSlot>>>,
}

impl JobCompleter {
    pub fn complete(mut self, result: Result<Vec<Data>>) {
        if let Some(slot) = self.slot.take() {
            deliver(&slot, result);
        }
    }
}

impl Drop for JobCompleter {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            deliver(
                &slot,
                Err(internal_error!("a job was cancelled before it finished")),
            );
        }
    }
}

fn deliver(slot: &Mutex<JobSlot>, result: Result<Vec<Data>>) {
    let wakers = {
        let mut slot = lock(slot);
        slot.result = Some(result);
        std::mem::take(&mut slot.wakers)
    };
    // Outside the lock: a woken poll locks it.
    for waker in wakers {
        waker.wake();
    }
}
