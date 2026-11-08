//! Slow work an op hands off: reading a file, decoding an image, parsing a
//! font. An op that waits returns a [`Job`] - a pure function of its inputs,
//! run off the pull - instead of its outputs, and the runtime runs it
//! through the [`Spawn`] its app gave it: the editor's runs it as a task, the
//! [`InlineSpawn`] at once, where there are no threads (a browser) or nothing
//! to wait for (the tests, a warm-up). Until a job is done, its op is
//! pending: what a pull does then is its [`EvaluationMode`]'s. See
//! `228-Async Ops as Jobs.md`.

use crate::graph::{Data, Key};
use crate::image_data::ImageData;
use crate::operations::font_system;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};
use utils::{ImageSize, Result, internal_error, lock};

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

/// How a consumer takes a job its evaluation needs and that is not done:
/// what it trades for not waiting. About jobs only - an evaluation never
/// waits on anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluationMode {
    /// Never waits: a pending op serves its last ready output, else its
    /// placeholder, else leaves the call showing its previous output. The
    /// preview, which shows a frame every frame.
    Live,
    /// Shows only what is current: a pending op makes the evaluation
    /// [`Evaluation::Pending`], to await and evaluate again. An export, a
    /// thumbnail, the tests.
    Await,
}

/// What an evaluation gave.
#[derive(Debug)]
pub enum Evaluation<T> {
    /// Everything it computed from was current.
    Done(T),
    /// `Live` only: computed, in part, from what stands in for jobs not
    /// done - a previous output, a placeholder.
    Loading(T),
    /// `Await` only: what it waits on. A step that is pending is finished
    /// by the next one, which advances no clock.
    Pending(PendingJobs),
}

impl<T> Evaluation<T> {
    pub fn map<U>(self, transform: impl FnOnce(T) -> U) -> Evaluation<U> {
        match self {
            Evaluation::Done(value) => Evaluation::Done(transform(value)),
            Evaluation::Loading(value) => Evaluation::Loading(transform(value)),
            Evaluation::Pending(jobs) => Evaluation::Pending(jobs),
        }
    }

    /// What it gave, for a caller whose jobs are never left pending - its
    /// runtime's spawner runs them at once: a bug otherwise.
    pub fn into_done(self) -> Result<T> {
        match self {
            Evaluation::Done(value) => Ok(value),
            Evaluation::Loading(_) | Evaluation::Pending(_) => Err(internal_error!(
                "a job was left pending, with a spawner that runs them at once"
            )),
        }
    }

    /// What it gave, `None` while it is pending.
    pub fn value(self) -> Option<T> {
        match self {
            Evaluation::Done(value) | Evaluation::Loading(value) => Some(value),
            Evaluation::Pending(_) => None,
        }
    }
}

/// What a `Live` pull shows for an op's outputs while they are pending and
/// it has none ready from before (`Operation::placeholder_while_pending`):
/// keyed as a constant of its type, so what is computed from it is cached
/// like anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Placeholder {
    TransparentImage,
    DefaultFont,
}

impl Placeholder {
    pub(crate) fn key(self) -> Key {
        Key::of(&("placeholder while pending", self))
    }

    pub(crate) fn outputs(self) -> Vec<Data> {
        match self {
            Placeholder::TransparentImage => vec![Data::Image(ImageData::flat_color(
                Key::of(&(self.key(), 0)),
                0.,
                0.,
                0.,
                0.,
                ImageSize::ONE_PIXEL,
            ))],
            Placeholder::DefaultFont => vec![Data::FontSystem(Arc::new(Mutex::new(
                font_system(&[]),
            )))],
        }
    }
}

/// A spawned job's result, once it is done. Cheap to clone: every clone
/// reads the same result, and the job is wanted while any clone lives.
#[derive(Clone)]
pub struct JobHandle(Arc<JobShared>);

struct JobShared {
    slot: Mutex<JobSlot>,
    /// What keeps the job running, which its spawner gave: dropped with the
    /// last handle, it may cancel the job (the editor's task handle).
    keeps_running: Mutex<Option<Box<dyn Any + Send>>>,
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
    /// The completer does not keep the job wanted: a result nobody holds a
    /// handle for any more is dropped.
    pub fn new() -> (Self, JobCompleter) {
        let shared = Arc::new(JobShared {
            slot: Mutex::default(),
            keeps_running: Mutex::new(None),
        });
        let completer = JobCompleter(Some(Arc::downgrade(&shared)));
        (Self(shared), completer)
    }

    /// Keeps `keeps_running` for as long as a clone of the handle lives:
    /// what the spawner runs the job under.
    pub fn keep_running(&self, keeps_running: impl Any + Send) {
        *lock(&self.0.keeps_running) = Some(Box::new(keeps_running));
    }

    /// The job's result, once it is done.
    pub fn try_result(&self) -> Option<Result<Vec<Data>>> {
        lock(&self.0.slot).result.clone()
    }

    pub fn is_done(&self) -> bool {
        lock(&self.0.slot).result.is_some()
    }

    /// Ready once the job is done.
    fn poll_done(&self, context: &mut Context<'_>) -> Poll<()> {
        let mut slot = lock(&self.0.slot);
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
/// Await it by reference and keep it until then: it holds the jobs'
/// results, which a step of the simulation in between would otherwise let
/// go of.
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
pub struct JobCompleter(Option<Weak<JobShared>>);

impl JobCompleter {
    pub fn complete(mut self, result: Result<Vec<Data>>) {
        if let Some(shared) = self.0.take() {
            deliver(&shared, result);
        }
    }
}

impl Drop for JobCompleter {
    fn drop(&mut self) {
        if let Some(shared) = self.0.take() {
            deliver(
                &shared,
                Err(internal_error!("a job was cancelled before it finished")),
            );
        }
    }
}

fn deliver(shared: &Weak<JobShared>, result: Result<Vec<Data>>) {
    // Nobody wants it any more.
    let Some(shared) = shared.upgrade() else {
        return;
    };
    let wakers = {
        let mut slot = lock(&shared.slot);
        slot.result = Some(result);
        std::mem::take(&mut slot.wakers)
    };
    // Outside the lock: a woken poll locks it.
    for waker in wakers {
        waker.wake();
    }
}

/// The jobs under way, by the key of the op whose outputs they compute: two
/// simulations asking for one key share one job. Holds them weakly: a job
/// lives as long as a simulation that asked for it in its last step, or an
/// awaiting [`PendingJobs`], holds a handle.
#[derive(Debug, Default)]
pub(crate) struct JobTable(Mutex<HashMap<Key, Weak<JobShared>>>);

impl JobTable {
    /// The job computing `key`'s outputs, if one is held.
    fn find(&self, key: Key) -> Option<JobHandle> {
        let mut jobs = lock(&self.0);
        let found = jobs.get(&key)?.upgrade().map(JobHandle);
        if found.is_none() {
            jobs.remove(&key);
        }
        found
    }

    /// The job computing `key`'s outputs, `job` spawned by `spawner` unless
    /// one is already held.
    fn find_or_spawn(&self, key: Key, job: Job, spawner: &dyn Spawn) -> JobHandle {
        if let Some(found) = self.find(key) {
            return found;
        }
        // Outside the lock: an inline spawner runs the job here.
        let spawned = spawner.spawn(job);
        let mut jobs = lock(&self.0);
        jobs.retain(|_, job| job.strong_count() > 0);
        jobs.insert(key, Arc::downgrade(&spawned.0));
        spawned
    }
}

/// Where a job is, for a pull asking for its op's outputs.
pub(crate) enum JobStatus {
    /// Its result is the op's outputs.
    Done(Result<Vec<Data>>),
    Pending,
}

/// What a pull runs its ops' jobs with, and the jobs it asked for: what its
/// simulation holds after it, so a job runs on while asked for.
pub(crate) struct PullJobs<'a> {
    table: &'a JobTable,
    spawner: &'a dyn Spawn,
    pub mode: EvaluationMode,
    asked: RefCell<HashMap<Key, JobHandle>>,
}

impl<'a> PullJobs<'a> {
    pub fn new(table: &'a JobTable, spawner: &'a dyn Spawn, mode: EvaluationMode) -> Self {
        Self {
            table,
            spawner,
            mode,
            asked: RefCell::default(),
        }
    }

    /// Whether a job computing `key`'s outputs is under way and not done:
    /// what the key pass asks before it keys the op's readers.
    pub fn is_pending(&self, key: Key) -> bool {
        self.table
            .find(key)
            .is_some_and(|job| !self.ask(key, job).is_done())
    }

    /// Where the job computing `key`'s outputs is, `job` spawned unless one
    /// is under way already.
    pub fn run(&self, key: Key, job: Job) -> JobStatus {
        let job = self.ask(key, self.table.find_or_spawn(key, job, self.spawner));
        match job.try_result() {
            Some(result) => JobStatus::Done(result),
            None => JobStatus::Pending,
        }
    }

    fn ask(&self, key: Key, job: JobHandle) -> JobHandle {
        self.asked.borrow_mut().insert(key, job.clone());
        job
    }

    /// The jobs the pull asked for.
    pub fn into_asked(self) -> HashMap<Key, JobHandle> {
        self.asked.into_inner()
    }
}
