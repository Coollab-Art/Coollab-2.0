use crate::record::{Interest, Record};
use crate::scheduler::{Inner, current_record};
use crate::{ProgressInfo, TaskId, TaskState};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};
use utils::{Error, Result};
use utils::{internal_error, lock, user_error};

/// The attachment a cancelled task's awaiters find on their error.
/// Recognize it with [`is_cancelled`], never by message.
#[derive(Debug)]
pub struct Cancelled;

pub(crate) fn cancelled_error() -> Error {
    user_error!("the task was cancelled").attach(Cancelled)
}

/// Whether `error` is, or comes from, a task's cancellation: the
/// [`Cancelled`] attachment is on it or on a child. Says why a task failed,
/// not whether to report it - that is [`TaskHandle::try_end`].
pub fn is_cancelled(error: &Error) -> bool {
    error.find::<Cancelled>().is_some()
}

/// A task's output, set once, then read by any number of handles - or taken
/// by the one handle that wants it, when nobody else does.
pub(crate) struct Shared<T> {
    slot: Mutex<Slot<T>>,
    wakers: Mutex<Vec<Waker>>,
}

enum Slot<T> {
    Empty,
    Set(Result<T>),
    Taken,
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self {
            slot: Mutex::new(Slot::Empty),
            wakers: Mutex::new(Vec::new()),
        }
    }
}

/// How a handle came to be, which says whether its interest in the task is
/// already counted.
pub(crate) enum Origin {
    /// The spawner's handle: counted by `Record::new`.
    Spawn,
    /// A `Dedup` joiner's handle: counted now, under the keyed map's lock.
    Join,
}

impl<T> Shared<T> {
    pub fn set(&self, output: Result<T>) {
        {
            let mut slot = lock(&self.slot);
            // Set once, by the wrapper future, which runs once.
            if let Slot::Empty = *slot {
                *slot = Slot::Set(output);
            }
        }
        // Woken outside the lock: a wake runs a scheduler's `schedule`, or
        // whatever an awaiter outside the system does in its waker.
        let wakers: Vec<Waker> = lock(&self.wakers).drain(..).collect();
        for waker in wakers {
            waker.wake();
        }
    }

    /// The output, moved out: whoever reads it after gets an internal error.
    fn take(&self) -> Option<Result<T>> {
        let mut slot = lock(&self.slot);
        match std::mem::replace(&mut *slot, Slot::Taken) {
            Slot::Empty => {
                *slot = Slot::Empty;
                None
            }
            Slot::Set(output) => Some(output),
            Slot::Taken => Some(Err(taken_error())),
        }
    }

    fn register(&self, waker: &Waker) {
        let mut wakers = lock(&self.wakers);
        if !wakers.iter().any(|stored| stored.will_wake(waker)) {
            wakers.push(waker.clone());
        }
    }
}

impl<T: Clone> Shared<T> {
    pub fn get(&self) -> Option<Result<T>> {
        match &*lock(&self.slot) {
            Slot::Empty => None,
            Slot::Set(output) => Some(output.clone()),
            Slot::Taken => Some(Err(taken_error())),
        }
    }
}

fn taken_error() -> Error {
    internal_error!("a task's output was read after a handle took it")
}

/// How a task ended, as [`TaskHandle::try_end`] reports it. Why a task whose
/// awaited child was cancelled is `Failed`, not `Cancelled`:
/// `204-Error Reporting.md`.
#[derive(Debug)]
pub enum TaskEnd<T> {
    Done(T),
    Failed(Error),
    /// The task's own owner no longer wanted it (its handle was dropped, it
    /// was superseded, the app quit, a force cancel). Nobody acts on it, so
    /// it carries no error.
    Cancelled,
}

/// A spawned task, as its spawner holds it: a future for its output, plus
/// cancel and inspection. The handle is one of the task's interests:
/// dropping it withdraws that interest, and the task is cancelled once
/// nobody is left wanting it - a `Dedup` spawn hands out another handle to
/// the same task, a child's parent wants it until it ends, and a
/// [`crate::WhenUnwanted::Continue`] task wants itself (`192-Task System.md`).
pub struct TaskHandle<T> {
    shared: Arc<Shared<T>>,
    record: Arc<Record>,
    tasks: Weak<Inner>,
    /// Whether this handle still counts among the task's interests;
    /// `false` once detached.
    owns: bool,
    /// The task that last polled this handle, registered on the awaited
    /// record for its family, until this handle goes.
    awaiter: Option<TaskId>,
}

impl<T> std::fmt::Debug for TaskHandle<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskHandle")
            .field("id", &self.record.id)
            .field("name", &self.record.name)
            .field("state", &self.record.state())
            .finish()
    }
}

impl<T> TaskHandle<T> {
    pub(crate) fn new(
        shared: Arc<Shared<T>>,
        record: Arc<Record>,
        tasks: Weak<Inner>,
        origin: Origin,
    ) -> Self {
        if let Origin::Join = origin {
            record.add_handle_interest();
        }
        Self {
            shared,
            record,
            tasks,
            owns: true,
            awaiter: None,
        }
    }

    pub fn id(&self) -> TaskId {
        self.record.id
    }

    pub(crate) fn record(&self) -> &Arc<Record> {
        &self.record
    }

    pub fn state(&self) -> TaskState {
        self.record.state()
    }

    pub fn is_finished(&self) -> bool {
        self.record.is_finished()
    }

    /// Since the task was spawned. What a "still working" indicator waits on
    /// before showing.
    pub fn age(&self) -> std::time::Duration {
        web_time::Instant::now().saturating_duration_since(self.record.created_at())
    }

    /// [`Self::try_end`], moving the output out instead of cloning it: for
    /// an output that is big, or not `Clone`. Only for a handle nobody
    /// shares - another handle to the same task (a `Dedup` joiner's) would
    /// find the output gone, so taking from a shared one fails internally
    /// (`192-Task System.md`).
    pub fn try_take_end(&self) -> Option<TaskEnd<T>> {
        self.end_with(|shared| {
            if self.record.handle_count() > 1 {
                return Some(Err(internal_error!(
                    "the output of {} was taken while other handles share it",
                    self.record.name
                )));
            }
            shared.take()
        })
    }

    /// The task's end, its output read by `output` once the record is
    /// terminal.
    fn end_with(&self, output: impl FnOnce(&Shared<T>) -> Option<Result<T>>) -> Option<TaskEnd<T>> {
        // The output lands before the record turns terminal
        // (`Inner::finish_delivering`), so the state is the gate: once it is
        // terminal, the output is there.
        if !self.record.is_finished() {
            return None;
        }
        Some(match self.record.state() {
            TaskState::Cancelled => TaskEnd::Cancelled,
            _ => match output(&self.shared) {
                Some(Ok(value)) => TaskEnd::Done(value),
                Some(Err(error)) => TaskEnd::Failed(error),
                // A panic outside the task's own poll (a destructor's) ends
                // the record without running the wrapper that delivers the
                // output.
                None => TaskEnd::Failed(self.record.error().unwrap_or_else(|| {
                    internal_error!("{} ended without an output", self.record.name)
                })),
            },
        })
    }

    /// How far the task is, for whoever shows it on the task's behalf: an
    /// MCP progress notification.
    pub fn progress(&self) -> ProgressInfo {
        self.record.progress.snapshot()
    }

    /// Stops the task whatever else wants it: a force cancel.
    pub fn cancel(&self) {
        if let Some(tasks) = self.tasks.upgrade() {
            tasks.cancel(self.record.id);
        }
    }

    /// Makes the task its own interest, so it outlives this handle - and
    /// every other - whatever its [`crate::WhenUnwanted`] says. Only a force cancel
    /// ends it from here on.
    pub fn detach(mut self) {
        self.record.add_own_interest();
        self.owns = false;
        self.record.withdraw_interest(Interest::Handle);
    }
}

impl<T: Clone> TaskHandle<T> {
    /// How the task ended, if it has, without awaiting. What a frame loop
    /// calls each frame, and the way to decide whether to report a failure:
    /// a [`TaskEnd::Cancelled`] task's owner no longer wanted it, while a
    /// task that failed for want of work cancelled under it is
    /// [`TaskEnd::Failed`], its error still [`is_cancelled`].
    pub fn try_end(&self) -> Option<TaskEnd<T>> {
        self.end_with(Shared::get)
    }

    /// The output if it has landed, without awaiting. Test-only: it can say
    /// `Some` while the record is not yet terminal, which the model test
    /// checks and no consumer should have to think about.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn try_output(&self) -> Option<Result<T>> {
        self.shared.get()
    }
}

impl<T: Clone> Future for TaskHandle<T> {
    type Output = Result<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The awaiter's importance becomes ours for as long as it awaits: an
        // export awaiting a compile lifts the compile.
        if let Some(awaiter) = current_record()
            && self.awaiter != Some(awaiter.id)
        {
            if let Some(previous) = self.awaiter {
                self.record.remove_awaiter(previous);
            }
            self.record.add_awaiter(&awaiter);
            self.awaiter = Some(awaiter.id);
        }
        // Register before reading, so a set between the two still wakes us.
        self.shared.register(cx.waker());
        match self.shared.get() {
            Some(output) => Poll::Ready(output),
            None => Poll::Pending,
        }
    }
}

impl<T> Drop for TaskHandle<T> {
    fn drop(&mut self) {
        if let Some(awaiter) = self.awaiter {
            self.record.remove_awaiter(awaiter);
        }
        if !self.owns {
            return;
        }
        self.owns = false;
        match self.tasks.upgrade() {
            Some(tasks) => tasks.withdraw(&self.record, Interest::Handle),
            // The registry is gone: nothing left to cancel.
            None => {
                self.record.withdraw_interest(Interest::Handle);
            }
        }
    }
}
