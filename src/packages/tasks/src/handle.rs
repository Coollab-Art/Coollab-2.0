use crate::record::{Interest, Record};
use crate::scheduler::{Inner, current_record};
use crate::{ProgressInfo, TaskId, TaskState};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::{Context, Poll, Waker};
use utils::lock;
use utils::{Error, Result};

/// The marker a cancelled task's awaiters get. Recognize it with
/// [`is_cancelled`], never by message.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "the task was cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub(crate) fn cancelled_error() -> Error {
    Box::new(Cancelled)
}

/// Whether `error` is a task's cancellation, itself or in its `source` chain
/// (a [`SharedError`] wraps one when several handles await the task).
pub fn is_cancelled(error: &Error) -> bool {
    utils::is_in_chain::<Cancelled>(error)
}

/// A task's error as every handle awaiting it sees it. `utils::Error` is
/// not `Clone`, so the one error is shared and handed out wrapped; its
/// classification (`utils::is_internal`, [`is_cancelled`]) is still read
/// through `source`.
#[derive(Clone, Debug)]
pub struct SharedError(Arc<Error>);

impl std::fmt::Display for SharedError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl std::error::Error for SharedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&**self.0)
    }
}

/// A task's output, set once, awaited by any number of handles.
pub(crate) struct Shared<T> {
    slot: OnceLock<std::result::Result<T, SharedError>>,
    wakers: Mutex<Vec<Waker>>,
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self {
            slot: OnceLock::new(),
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

impl<T: Clone> Shared<T> {
    pub fn set(&self, output: Result<T>) {
        // A second set is a bug in this crate, not in the task: the one
        // place that sets it is the wrapper future, which runs once.
        let _ = self
            .slot
            .set(output.map_err(|error| SharedError(Arc::new(error))));
        // Woken outside the lock: a wake runs a scheduler's `schedule`, or
        // whatever an awaiter outside the system does in its waker.
        let wakers: Vec<Waker> = lock(&self.wakers).drain(..).collect();
        for waker in wakers {
            waker.wake();
        }
    }

    pub fn get(&self) -> Option<Result<T>> {
        self.slot.get().map(|output| match output {
            Ok(value) => Ok(value.clone()),
            Err(error) => Err(Box::new(error.clone()) as Error),
        })
    }

    fn register(&self, waker: &Waker) {
        let mut wakers = lock(&self.wakers);
        if !wakers.iter().any(|stored| stored.will_wake(waker)) {
            wakers.push(waker.clone());
        }
    }
}

/// A spawned task, as its spawner holds it: a future for its output, plus
/// cancel and inspection. The handle is one of the task's interests:
/// dropping it withdraws that interest, and the task is cancelled once
/// nobody is left wanting it - a `Dedup` spawn hands out another handle to
/// the same task, a child's parent wants it until it ends, and a
/// [`WhenUnwanted::Continue`] task wants itself (`192-Task System.md`).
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

impl<T: Clone> TaskHandle<T> {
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

    /// The output if the task has finished, without awaiting. What a frame
    /// loop calls each frame.
    pub fn try_output(&self) -> Option<Result<T>> {
        self.shared.get()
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
    /// every other - whatever its [`WhenUnwanted`] says. Only a force cancel
    /// ends it from here on.
    pub fn detach(mut self) {
        self.record.add_own_interest();
        self.owns = false;
        self.record.withdraw_interest(Interest::Handle);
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
