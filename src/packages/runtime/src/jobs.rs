//! Slow work an op hands off: reading a file, decoding an image, parsing a
//! font, awaiting a GPU readback. An op that waits returns a [`Job`] - a
//! pure function of its inputs, run off the pull - instead of its outputs,
//! and the runtime runs it
//! through the [`Spawn`] its app gave it: the editor's runs it as a task, the
//! [`InlineSpawn`] at once. Until a job is done, its op is pending: what a
//! pull does then, and what it gives, is its [`EvaluationMode`]'s - [`Live`]
//! or [`Await`], a type the caller names. See `228-Async Ops as Jobs.md`.

use crate::buffer_data::PendingBufferReadback;
use crate::count_data::integer_of_count;
use crate::gpu::readback::PendingReadback;
use crate::graph::{Data, Key};
use crate::image_data::{ImageData, ImageSpan};
use crate::operations::default_font_system;
use crate::operations::prelude::DataType;
use crate::operations::prelude::OperationKind;
use slots::{Encoding, Format, Stored};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use utils::{Error, ImageSize, Result, ResultExt, internal_error, lock};
use web_time::Instant;

/// Work an op hands off instead of doing it inside the pull: a pure function
/// of the op's inputs, which become its outputs. It makes no GPU object:
/// what it returns is CPU data. The runtime hands off one of its own too,
/// opening the audio input (`AudioService`), which outputs nothing: the
/// capture it opens goes back through a channel of its own.
pub struct Job {
    /// What the job is, for whoever lists it.
    pub name: String,
    pub lane: JobLane,
    pub work: JobWork,
}

/// Whether anything waits on a job yet, which says how its spawner ranks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobPriority {
    /// A pull waits on it: an op's outputs, the audio input opening.
    Awaited,
    /// Work done ahead of a later pull that will want it
    /// (`PullJobs::spawn_ahead`).
    Ahead,
}

/// What a job does.
pub enum JobWork {
    /// Computes the op's outputs.
    Compute(Box<dyn FnOnce() -> Result<Vec<Data>> + Send>),
    /// Awaits readbacks the op submitted, then decodes them into the op's
    /// outputs: a task awaits them without holding a thread.
    Readback(Box<dyn ReadbackJob>),
}

/// Readbacks a job awaits: a future of the op's outputs.
pub trait ReadbackJob: Send {
    fn poll_outputs(&mut self, context: &mut Context<'_>) -> Poll<Result<Vec<Data>>>;

    /// Blocks until the outputs are here. Native only: a browser cannot wait
    /// on the GPU.
    #[cfg(not(target_arch = "wasm32"))]
    fn wait(self: Box<Self>) -> Result<Vec<Data>>;
}

/// The readbacks of an op's outputs, one per output, all submitted at once.
pub(crate) struct ReadbackOutputs(pub(crate) Vec<ReadbackOutput>);

/// The readback of one output: a buffer, or a count read back as an
/// `Integer`; its output once read, an option holding it (`landed`).
pub(crate) enum ReadbackOutput {
    Buffer(PendingBufferReadback),
    Count(PendingReadback<u32>),
    Read(Data),
}

impl ReadbackOutput {
    /// The output of `data` the CPU already holds - a Table's single value - read as it is.
    pub(crate) fn on_the_cpu(data: Data) -> Self {
        ReadbackOutput::Read(landed(data))
    }

    /// Its output, once read.
    fn poll_read(&mut self, context: &mut Context<'_>) -> Poll<Result<()>> {
        let read = match self {
            ReadbackOutput::Buffer(pending) => match Pin::new(pending).poll(context) {
                Poll::Ready(read) => read.map(Data::Buffer),
                Poll::Pending => return Poll::Pending,
            },
            ReadbackOutput::Count(pending) => match Pin::new(pending).poll(context) {
                Poll::Ready(read) => read.map(integer_of_count),
                Poll::Pending => return Poll::Pending,
            },
            ReadbackOutput::Read(_) => return Poll::Ready(Ok(())),
        };
        Poll::Ready(read.map(|read| *self = ReadbackOutput::Read(landed(read))))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn wait(self) -> Result<Data> {
        match self {
            ReadbackOutput::Buffer(pending) => pending
                .wait_and_read()
                .map(|read| landed(Data::Buffer(read))),
            ReadbackOutput::Count(pending) => pending
                .wait_and_read()
                .map(|read| landed(integer_of_count(read))),
            ReadbackOutput::Read(read) => Ok(read),
        }
    }
}

/// What a readback outputs once `read` landed: an option holding it, which
/// its placeholder holds nothing of (`Placeholder::NothingReadBack`).
fn landed(read: Data) -> Data {
    Data::Option(Some(Box::new(read)))
}

impl ReadbackJob for ReadbackOutputs {
    fn poll_outputs(&mut self, context: &mut Context<'_>) -> Poll<Result<Vec<Data>>> {
        // Polls them all, so each registers the waker.
        let mut all_read = true;
        for output in &mut self.0 {
            match output.poll_read(context) {
                Poll::Ready(Ok(())) => {}
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => all_read = false,
            }
        }
        if !all_read {
            return Poll::Pending;
        }
        Poll::Ready(
            std::mem::take(&mut self.0)
                .into_iter()
                .map(|output| match output {
                    ReadbackOutput::Read(read) => Ok(read),
                    ReadbackOutput::Buffer(_) | ReadbackOutput::Count(_) => {
                        Err(internal_error!("a readback polled read is not"))
                    }
                })
                .collect(),
        )
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn wait(self: Box<Self>) -> Result<Vec<Data>> {
        self.0.into_iter().map(ReadbackOutput::wait).collect()
    }
}

impl JobWork {
    /// The outputs, the thread blocked until they are here: what an inline
    /// spawner does. A readback cannot block in a browser.
    pub fn run_blocking(self) -> Result<Vec<Data>> {
        match self {
            JobWork::Compute(compute) => compute(),
            #[cfg(not(target_arch = "wasm32"))]
            JobWork::Readback(readback) => readback.wait(),
            #[cfg(target_arch = "wasm32")]
            JobWork::Readback(_) => {
                Err(utils::unsupported_in_browser!("waiting on a GPU readback"))
            }
        }
    }

    /// The outputs, a readback awaited.
    pub async fn run(self) -> Result<Vec<Data>> {
        match self {
            JobWork::Compute(compute) => compute(),
            JobWork::Readback(mut readback) => {
                std::future::poll_fn(|context| readback.poll_outputs(context)).await
            }
        }
    }
}

/// What a job op does when a pull wants a job of a new key while its last
/// one still runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobSuccession {
    /// Starts the new one at once: the running one is cancelled once
    /// nothing wants it - a file whose path changed.
    StartAtOnce,
    /// Waits for the running one, which stands in once done: a readback,
    /// whose key changes every step, would otherwise be cancelled before
    /// it is ever done.
    OneInFlight,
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
    /// Starts `job`, the work of an op of `kind` (`AudioInput` for opening
    /// the audio input), ranked by `priority`, and returns what its result
    /// arrives through. Dropping every clone of the handle says nobody wants
    /// the job any more.
    fn spawn(&self, kind: OperationKind, priority: JobPriority, job: Job) -> JobHandle;

    /// Whether `spawn` runs the job on the spot and returns its handle done:
    /// a pull then counts on a job's result in the pull that starts it, and
    /// leaves nothing pending.
    fn is_inline(&self) -> bool;
}

/// Runs each job at once, on the thread that asks for it: nothing is ever
/// left pending, and a slow job blocks its pull.
#[derive(Debug, Default, Clone, Copy)]
pub struct InlineSpawn;

impl Spawn for InlineSpawn {
    fn spawn(&self, kind: OperationKind, _priority: JobPriority, job: Job) -> JobHandle {
        let (handle, completer) = JobHandle::new();
        // Its own scope: the pull starts it outside its op's `execute` scope,
        // and no task's scope times it here.
        let _scope = tracing::info_span!("job", kind = <&'static str>::from(kind)).entered();
        completer.complete(job.work.run_blocking());
        handle
    }

    fn is_inline(&self) -> bool {
        true
    }
}

/// What an evaluation trades for not waiting on a job its ops need and that
/// is not done, and so what it gives: [`Live`] or [`Await`]. About jobs only:
/// an evaluation never waits on anything else.
pub trait EvaluationMode: sealed::Sealed {
    /// What an evaluation computing a `T` gives.
    type Outcome<T>;

    #[doc(hidden)]
    const KIND: ModeKind;

    /// The outcome of a pull, what it computed given by `finish_output`:
    /// `pending` when its output waits on a job and nothing stands in for
    /// it, `loading` when it computed from what stands in for a pending op,
    /// `held` the jobs it holds.
    #[doc(hidden)]
    fn outcome<T>(
        pending: bool,
        loading: bool,
        held: &HashMap<Key, JobHandle>,
        finish_output: impl FnOnce() -> Result<T>,
    ) -> Result<Self::Outcome<T>>;

    /// Whether `outcome` waits on jobs: a step that does is finished by the
    /// next one.
    #[doc(hidden)]
    fn is_pending<T>(outcome: &Self::Outcome<T>) -> bool;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Live {}
    impl Sealed for super::Await {}
}

/// Never waits: a pending op shows its previous output, else its
/// placeholder, else leaves the call showing its previous output.
#[derive(Debug, Clone, Copy)]
pub struct Live;

/// Shows only what is current: a pending op makes the evaluation
/// [`AwaitedEvaluation::Pending`], to await and evaluate again.
#[derive(Debug, Clone, Copy)]
pub struct Await;

/// The run-time side of an [`EvaluationMode`], which the pull branches on
/// op by op. Crate-private: `pub` only because the trait names it, and the
/// crate does not export it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeKind {
    Live,
    Await,
}

/// What a [`Live`] evaluation gave.
#[derive(Debug)]
pub enum LiveEvaluation<T> {
    /// Nothing it computed from is loading: at most a frame behind, from an
    /// op keeping one job in flight.
    Done(T),
    /// Computed, in part, from what stands in for jobs not done - a
    /// previous output, a placeholder.
    Loading(T),
}

impl<T> LiveEvaluation<T> {
    pub fn into_value(self) -> T {
        match self {
            LiveEvaluation::Done(value) | LiveEvaluation::Loading(value) => value,
        }
    }

    /// Maps what it gave, still done or loading.
    pub fn map<U>(self, transform: impl FnOnce(T) -> U) -> LiveEvaluation<U> {
        match self {
            LiveEvaluation::Done(value) => LiveEvaluation::Done(transform(value)),
            LiveEvaluation::Loading(value) => LiveEvaluation::Loading(transform(value)),
        }
    }
}

impl EvaluationMode for Live {
    type Outcome<T> = LiveEvaluation<T>;

    const KIND: ModeKind = ModeKind::Live;

    /// A pending output, with nothing standing in, is loading too.
    fn outcome<T>(
        pending: bool,
        loading: bool,
        _held: &HashMap<Key, JobHandle>,
        finish_output: impl FnOnce() -> Result<T>,
    ) -> Result<LiveEvaluation<T>> {
        let finished = finish_output()?;
        Ok(if pending || loading {
            LiveEvaluation::Loading(finished)
        } else {
            LiveEvaluation::Done(finished)
        })
    }

    fn is_pending<T>(_: &LiveEvaluation<T>) -> bool {
        false
    }
}

/// What an [`Await`] evaluation gave.
#[derive(Debug)]
pub enum AwaitedEvaluation<T> {
    /// Everything it computed from was current.
    Done(T),
    /// What it waits on. A step that is pending is finished by the next
    /// one, which advances no clock.
    Pending(PendingJobs),
}

impl<T> AwaitedEvaluation<T> {
    /// Maps what it gave, with a `transform` that may fail.
    pub fn try_map<U>(
        self,
        transform: impl FnOnce(T) -> Result<U>,
    ) -> Result<AwaitedEvaluation<U>> {
        Ok(match self {
            AwaitedEvaluation::Done(value) => AwaitedEvaluation::Done(transform(value)?),
            AwaitedEvaluation::Pending(jobs) => AwaitedEvaluation::Pending(jobs),
        })
    }

    /// What it gave, for a caller whose runtime's spawner is inline
    /// ([`Spawn::is_inline`]): a bug otherwise.
    pub fn into_done(self) -> Result<T> {
        match self {
            AwaitedEvaluation::Done(value) => Ok(value),
            AwaitedEvaluation::Pending(_) => Err(internal_error!(
                "a job was left pending, with a spawner that runs them at once"
            )),
        }
    }
}

impl EvaluationMode for Await {
    type Outcome<T> = AwaitedEvaluation<T>;

    const KIND: ModeKind = ModeKind::Await;

    /// Nothing stands in for a pending op: `loading` never is.
    fn outcome<T>(
        pending: bool,
        _loading: bool,
        held: &HashMap<Key, JobHandle>,
        finish_output: impl FnOnce() -> Result<T>,
    ) -> Result<AwaitedEvaluation<T>> {
        let running: Vec<JobHandle> = held
            .values()
            .filter(|job| job.is_running())
            .cloned()
            .collect();
        // A sink waiting on a job leaves the step unfinished too.
        if pending || !running.is_empty() {
            return Ok(AwaitedEvaluation::Pending(PendingJobs(running)));
        }
        Ok(AwaitedEvaluation::Done(finish_output()?))
    }

    fn is_pending<T>(outcome: &AwaitedEvaluation<T>) -> bool {
        matches!(outcome, AwaitedEvaluation::Pending(_))
    }
}

/// What a `Live` pull shows for an op's outputs while they are pending and
/// it has none from before (`Operation::placeholder_while_pending`): keyed
/// as a constant of its type, so what is computed from it is cached like
/// anything else.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Placeholder {
    TransparentImage,
    /// One pixel storing zeros, in an encoding of a ValueType that is not a
    /// colour: what a decoder of normal maps shows meanwhile. Its pair is
    /// verified once the pixel is made: an error there, never a missing
    /// placeholder.
    BlankImage {
        encoding: Encoding,
        format: Format,
    },
    DefaultFont,
    /// What a readback of these many parts shows before its first is done:
    /// an option holding nothing, for each part. Explicit, so every reader
    /// handles it: an empty buffer or a 0 count would read as data.
    NothingReadBack {
        parts: usize,
    },
}

impl Placeholder {
    /// What stands in for a pending output of `data_type`, if anything does.
    pub fn of_data_type(data_type: &DataType) -> Option<Self> {
        if data_type.is_texture() {
            Some(Placeholder::TransparentImage)
        } else if *data_type == DataType::FONT_SYSTEM {
            Some(Placeholder::DefaultFont)
        } else {
            None
        }
    }

    pub(crate) fn key(&self) -> Key {
        Key::of(&("placeholder while pending", self))
    }

    /// Builds what is slow to build of it, so that no frame does: where a
    /// executable that may need it is loaded.
    pub(crate) fn build_ahead(&self) {
        match self {
            Placeholder::TransparentImage
            | Placeholder::BlankImage { .. }
            | Placeholder::NothingReadBack { .. } => {}
            Placeholder::DefaultFont => {
                default_font_system();
            }
        }
    }

    pub(crate) fn outputs(&self) -> Result<Vec<Data>> {
        Ok(match self {
            Placeholder::TransparentImage => vec![Data::Image(ImageData::transparent(
                self.key().of_output(0),
                ImageSize::ONE_PIXEL,
            ))],
            Placeholder::BlankImage { encoding, format } => vec![Data::Image(ImageData::blank(
                self.key().of_output(0),
                Stored::new(*encoding, *format)
                    .internal_context("the placeholder of a pending image")?,
                ImageSize::ONE_PIXEL,
                ImageSpan::default(),
            ))],
            Placeholder::DefaultFont => vec![Data::FontSystem(default_font_system())],
            Placeholder::NothingReadBack { parts } => vec![Data::Option(None); *parts],
        })
    }
}

/// A spawned job's result, once it is done. Cheap to clone: every clone
/// reads the same result, and the job is wanted while any clone lives.
#[derive(Clone)]
pub struct JobHandle(Arc<JobShared>);

struct JobShared {
    slot: Mutex<JobSlot>,
    started_at: Instant,
    /// What keeps the job running, which its spawner gave: dropped with the
    /// last handle, it may cancel the job (the editor's task handle).
    held_while_wanted: Mutex<Option<Box<dyn Any + Send>>>,
}

struct JobSlot {
    state: SlotState,
    wakers: Vec<Waker>,
}

enum SlotState {
    Running,
    /// Shared, so that reading it is a reference count.
    Done(Result<Arc<[Data]>>),
    /// Its spawner dropped it unfinished: nobody gets a result, and whoever
    /// still wants one starts it again.
    Cancelled,
}

impl std::fmt::Debug for JobHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JobHandle")
            .field("is_running", &self.is_running())
            .finish()
    }
}

impl JobHandle {
    /// A handle not done yet, and what its spawner completes it through.
    /// The completer does not keep the job wanted: a result nobody holds a
    /// handle for any more is dropped.
    pub fn new() -> (Self, JobCompleter) {
        let shared = Arc::new(JobShared {
            slot: Mutex::new(JobSlot {
                state: SlotState::Running,
                wakers: Vec::new(),
            }),
            started_at: Instant::now(),
            held_while_wanted: Mutex::new(None),
        });
        let completer = JobCompleter(Some(Arc::downgrade(&shared)));
        (Self(shared), completer)
    }

    /// Keeps `kept` for as long as a clone of the handle lives: what the
    /// spawner runs the job under.
    pub fn hold_while_wanted(&self, kept: impl Any + Send) {
        *lock(&self.0.held_while_wanted) = Some(Box::new(kept));
    }

    pub(crate) fn status(&self) -> JobStatus {
        match &lock(&self.0.slot).state {
            SlotState::Running => JobStatus::Running,
            SlotState::Done(Ok(outputs)) => JobStatus::Done(outputs.clone()),
            SlotState::Done(Err(error)) => JobStatus::Failed(error.clone()),
            SlotState::Cancelled => JobStatus::NotStarted,
        }
    }

    fn running_for(&self) -> Duration {
        self.0.started_at.elapsed()
    }

    pub(crate) fn is_running(&self) -> bool {
        matches!(lock(&self.0.slot).state, SlotState::Running)
    }

    /// Ready once the job is no longer running.
    fn poll_ended(&self, context: &mut Context<'_>) -> Poll<()> {
        let mut slot = lock(&self.0.slot);
        if !matches!(slot.state, SlotState::Running) {
            return Poll::Ready(());
        }
        if !slot
            .wakers
            .iter()
            .any(|waker| waker.will_wake(context.waker()))
        {
            slot.wakers.push(context.waker().clone());
        }
        Poll::Pending
    }
}

/// The jobs an evaluation waits on: a future, ready once none is running,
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
        let mut ended = true;
        for job in &self.0 {
            ended &= job.poll_ended(context).is_ready();
        }
        if ended {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// Where a spawner delivers a job's result. Dropped without one, as when the
/// job is cancelled, the job is cancelled: whoever still wants it starts it
/// again.
pub struct JobCompleter(Option<Weak<JobShared>>);

impl JobCompleter {
    pub fn complete(mut self, result: Result<Vec<Data>>) {
        if let Some(shared) = self.0.take() {
            settle_job(&shared, SlotState::Done(result.map(Arc::from)));
        }
    }
}

impl Drop for JobCompleter {
    fn drop(&mut self) {
        if let Some(shared) = self.0.take() {
            settle_job(&shared, SlotState::Cancelled);
        }
    }
}

fn settle_job(shared: &Weak<JobShared>, state: SlotState) {
    // Nobody wants it any more.
    let Some(shared) = shared.upgrade() else {
        return;
    };
    let wakers = {
        let mut slot = lock(&shared.slot);
        slot.state = state;
        std::mem::take(&mut slot.wakers)
    };
    // Outside the lock: a woken poll locks it.
    for waker in wakers {
        waker.wake();
    }
}

/// Where the job computing an op's outputs is.
#[derive(Debug, Clone)]
pub(crate) enum JobStatus {
    /// Its result: the op's outputs.
    Done(Arc<[Data]>),
    /// It failed, and is not retried yet.
    Failed(Error),
    Running,
    /// Never started, cancelled, or due to be retried: the pull that needs
    /// it starts it.
    NotStarted,
}

/// How long a job that failed again waits before it is retried. A first
/// failure is retried at once: a file locked for a moment while an editor
/// saves it, a missing file that appears.
const RETRY_A_REPEATED_FAILURE_AFTER: Duration = Duration::from_secs(1);

/// How long a failure nobody asks for is kept: its count, which spaces its
/// retries, outlives a few retries, and a key nobody asks for again - a
/// path typed one letter at a time - is forgotten.
const FORGET_A_FAILURE_NOT_ASKED_FOR_AFTER: Duration = Duration::from_secs(10);

/// The jobs under way, by the key of the op whose outputs they compute: two
/// simulations asking for one key share one job. Holds them weakly: a job
/// lives as long as a simulation that asked for it in its last step, or an
/// awaiting [`PendingJobs`], holds a handle. A failure is kept while its
/// key is asked for.
#[derive(Debug, Default)]
pub(crate) struct JobTable(Mutex<JobTableEntries>);

#[derive(Debug, Default)]
struct JobTableEntries {
    running: HashMap<Key, Weak<JobShared>>,
    failures: HashMap<Key, Failure>,
}

#[derive(Debug)]
struct Failure {
    error: Error,
    /// How many times in a row the job failed.
    count: u32,
    retry_at: Instant,
    last_asked: Instant,
}

impl JobTable {
    /// Where the job computing `key`'s outputs is, with its handle while it
    /// has one worth holding; records a job found failed, which is then not
    /// retried before its time.
    fn look_up(&self, key: Key) -> (JobStatus, Option<JobHandle>) {
        lock(&self.0).look_up(key, Instant::now())
    }

    /// `job`, computing `key`'s outputs, started by `spawner`.
    fn start(&self, key: Key, kind: OperationKind, job: Job, spawner: &dyn Spawn) -> JobHandle {
        // Outside the lock: an inline spawner runs the job here.
        let started = spawner.spawn(kind, JobPriority::Awaited, job);
        lock(&self.0).insert_started(key, &started, Instant::now());
        started
    }
}

impl JobTableEntries {
    fn look_up(&mut self, key: Key, now: Instant) -> (JobStatus, Option<JobHandle>) {
        if let Some(shared) = self.running.get(&key).and_then(Weak::upgrade) {
            let handle = JobHandle(shared);
            match handle.status() {
                status @ JobStatus::Running => return (status, Some(handle)),
                status @ JobStatus::Done(_) => {
                    self.failures.remove(&key);
                    return (status, Some(handle));
                }
                JobStatus::Failed(error) => {
                    self.record_failure(key, error.clone(), now);
                    return (JobStatus::Failed(error), None);
                }
                JobStatus::NotStarted => {}
            }
        }
        self.running.remove(&key);
        let Some(failure) = self.failures.get_mut(&key) else {
            return (JobStatus::NotStarted, None);
        };
        failure.last_asked = now;
        if now < failure.retry_at {
            (JobStatus::Failed(failure.error.clone()), None)
        } else {
            (JobStatus::NotStarted, None)
        }
    }

    /// Records `started` under `key`, and forgets the jobs nobody holds and
    /// the failures nobody asked for in a while.
    fn insert_started(&mut self, key: Key, started: &JobHandle, now: Instant) {
        self.running.retain(|_, job| job.strong_count() > 0);
        self.failures.retain(|_, failure| {
            now.saturating_duration_since(failure.last_asked) < FORGET_A_FAILURE_NOT_ASKED_FOR_AFTER
        });
        self.running.insert(key, Arc::downgrade(&started.0));
    }

    /// Records that the job of `key` failed, which no longer runs.
    fn record_failure(&mut self, key: Key, error: Error, now: Instant) {
        self.running.remove(&key);
        let count = self.failures.get(&key).map_or(0, |failure| failure.count) + 1;
        let wait = if count == 1 {
            Duration::ZERO
        } else {
            RETRY_A_REPEATED_FAILURE_AFTER
        };
        self.failures.insert(
            key,
            Failure {
                error,
                count,
                retry_at: now + wait,
                last_asked: now,
            },
        );
    }
}

/// The jobs a pull holds, by the key of the op whose outputs they compute.
pub(crate) type HeldJobs = HashMap<Key, JobHandle>;

/// What a pull runs its ops' jobs with, and what it found of them: each
/// key's status, the same for the whole pull - a job ending meanwhile shows
/// in the next one, a job the pull starts as it is once started - and the
/// jobs it holds, which its simulation holds after it, so a job runs on
/// while asked for.
pub(crate) struct PullJobs<'a> {
    table: &'a JobTable,
    spawner: &'a dyn Spawn,
    pub mode: ModeKind,
    statuses: RefCell<HashMap<Key, JobStatus>>,
    held: RefCell<HeldJobs>,
    /// The most the user waits on of what this pull computed from in place
    /// of a pending op, `None` when nothing stood in.
    stood_in: Cell<Option<StandIn>>,
}

/// What stands in for a pending op, as the user sees it, ordered by how
/// much the user waits on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StandIn {
    /// Its last job, done, of an op keeping one in flight
    /// (`JobSuccession::OneInFlight`), while the job it waits on has run no
    /// longer than `LAGGING_AT_MOST`: a frame behind, as a video playing or
    /// a readback every step always is - nothing is loading
    /// (`348-Video Decoding as Jobs.md`).
    Lagging,
    /// Anything else: what the user waits for.
    Loading,
}

/// How long the job an op keeping one in flight waits on may run before
/// its last done job standing in is loading rather than a frame behind:
/// longer than a slow frame, shorter than a seek far into a video or
/// opening another one.
const LAGGING_AT_MOST: Duration = Duration::from_millis(300);

impl StandIn {
    /// What `op`'s last done job is, standing in while the job it waits on
    /// has been running for `waited_on_for`.
    pub(crate) fn of_a_done_job(keeps_one_job_in_flight: bool, waited_on_for: Duration) -> Self {
        if keeps_one_job_in_flight && waited_on_for <= LAGGING_AT_MOST {
            StandIn::Lagging
        } else {
            StandIn::Loading
        }
    }
}

impl<'a> PullJobs<'a> {
    pub fn new(table: &'a JobTable, spawner: &'a dyn Spawn, mode: ModeKind) -> Self {
        Self {
            table,
            spawner,
            mode,
            statuses: RefCell::default(),
            held: RefCell::default(),
            stood_in: Cell::new(None),
        }
    }

    /// Where the job computing `key`'s outputs is, as this pull sees it.
    pub fn status(&self, key: Key) -> JobStatus {
        if let Some(status) = self.statuses.borrow().get(&key) {
            return status.clone();
        }
        let (status, handle) = self.table.look_up(key);
        if let Some(handle) = handle {
            self.held.borrow_mut().insert(key, handle);
        }
        self.statuses.borrow_mut().insert(key, status.clone());
        status
    }

    /// How long the job computing `key`'s outputs has been running, `None`
    /// when it isn't.
    pub fn running_for(&self, key: Key) -> Option<Duration> {
        match self.status(key) {
            JobStatus::Running => self.held.borrow().get(&key).map(JobHandle::running_for),
            JobStatus::Done(_) | JobStatus::Failed(_) | JobStatus::NotStarted => None,
        }
    }

    /// Whether the spawner runs a job on the spot, which a pull can count
    /// on in the pull that starts it.
    pub fn runs_jobs_at_once(&self) -> bool {
        self.spawner.is_inline()
    }

    /// Starts `job`, the work of an op of `kind` computing `key`'s outputs:
    /// for a later pull to find, or this one under an inline spawner, which
    /// has run it by then. Its status, from now on, is the started job's, a
    /// failure recorded as one found by a later pull would be.
    pub fn start(&self, key: Key, kind: OperationKind, job: Job) {
        // Held until looked up: the table holds a job weakly.
        let _started = self.table.start(key, kind, job, self.spawner);
        self.statuses.borrow_mut().remove(&key);
        self.status(key);
    }

    /// `None` when the spawner runs jobs at once, which would make this pull
    /// wait on what nobody asked for yet; else starts `job`, work an op of
    /// `kind` does ahead of a later pull rather than its outputs, running
    /// while its handle lives.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            dead_code,
            reason = "only the video player, which a browser can't run, calls it"
        )
    )]
    pub fn spawn_ahead(&self, kind: OperationKind, job: Job) -> Option<JobHandle> {
        (!self.runs_jobs_at_once()).then(|| self.spawner.spawn(kind, JobPriority::Ahead, job))
    }

    /// Says the pull computed something from what stands in for a pending
    /// op, as `kind`.
    pub fn mark_stood_in(&self, kind: StandIn) {
        self.stood_in.set(self.stood_in.get().max(Some(kind)));
    }

    /// Something stood in for a pending op: what the pull computed moves
    /// once its job is done.
    pub fn has_stood_in(&self) -> bool {
        self.stood_in.get().is_some()
    }

    /// Something standing in is loading: what a `Live` pull says it is.
    pub fn is_loading(&self) -> bool {
        self.stood_in.get() == Some(StandIn::Loading)
    }

    /// The jobs the pull holds.
    pub fn into_held(self) -> HeldJobs {
        self.held.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video playing a frame behind shows no spinner, one seeking far or
    /// opening another file does once its job runs past a slow frame.
    #[test]
    fn a_done_job_standing_in_lags_only_while_the_job_it_waits_on_is_recent() {
        let slow_frame = Duration::from_millis(100);
        let seek = Duration::from_secs(2);
        assert_eq!(StandIn::of_a_done_job(true, slow_frame), StandIn::Lagging);
        assert_eq!(StandIn::of_a_done_job(true, seek), StandIn::Loading);
        assert_eq!(
            StandIn::of_a_done_job(false, Duration::ZERO),
            StandIn::Loading
        );
    }

    fn failed_once(key: Key, now: Instant) -> JobTableEntries {
        let mut jobs = JobTableEntries::default();
        jobs.record_failure(key, internal_error!("the file is missing"), now);
        jobs
    }

    fn start_another(jobs: &mut JobTableEntries, now: Instant) {
        let (started, _completer) = JobHandle::new();
        jobs.insert_started(Key::of(&"another"), &started, now);
    }

    #[test]
    fn a_failure_nobody_asks_for_is_forgotten() {
        let key = Key::of(&"typed");
        let start = Instant::now();
        let mut jobs = failed_once(key, start);
        start_another(&mut jobs, start + FORGET_A_FAILURE_NOT_ASKED_FOR_AFTER);
        assert!(jobs.failures.is_empty());
    }

    #[test]
    fn a_failure_asked_for_every_pull_keeps_its_count() {
        let key = Key::of(&"missing");
        let start = Instant::now();
        let mut jobs = failed_once(key, start);
        let mut now = start;
        while now < start + FORGET_A_FAILURE_NOT_ASKED_FOR_AFTER * 2 {
            now += Duration::from_secs(1);
            jobs.look_up(key, now);
            start_another(&mut jobs, now);
        }
        jobs.record_failure(key, internal_error!("still missing"), now);
        assert_eq!(
            jobs.failures.get(&key).map(|failure| failure.count),
            Some(2)
        );
    }
}
