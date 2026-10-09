use crate::record::Record;
use crate::scheduler::{Inner, current_record};
use crate::{HandleDrop, TaskId, TaskState};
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

impl<T: Clone> Shared<T> {
    pub fn set(&self, output: Result<T>) {
        // A second set is a bug in this crate, not in the task: the one
        // place that sets it is the wrapper future, which runs once.
        let _ = self
            .slot
            .set(output.map_err(|error| SharedError(Arc::new(error))));
        for waker in lock(&self.wakers).drain(..) {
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
/// cancel and inspection. What dropping it does is the task's
/// [`HandleDrop`]; a handle from a `Dedup` spawn never cancels on drop, since
/// the task was somebody else's first.
pub struct TaskHandle<T> {
    shared: Arc<Shared<T>>,
    record: Arc<Record>,
    tasks: Weak<Inner>,
    /// Whether dropping this handle may cancel the task.
    owns: bool,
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
        owns: bool,
    ) -> Self {
        Self {
            shared,
            record,
            tasks,
            owns,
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

    pub fn cancel(&self) {
        if let Some(tasks) = self.tasks.upgrade() {
            tasks.cancel(self.record.id);
        }
    }

    /// Lets the task outlive this handle whatever its [`HandleDrop`] says.
    pub fn detach(mut self) {
        self.owns = false;
    }
}

impl<T: Clone> Future for TaskHandle<T> {
    type Output = Result<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The awaiter's importance becomes ours: an export awaiting a compile
        // lifts the compile.
        if let Some(awaiter) = current_record() {
            self.record.boost_to(awaiter.effective_family());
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
        if self.owns
            && self.record.policy.handle_drop == HandleDrop::Cancel
            && !self.record.is_finished()
            && let Some(tasks) = self.tasks.upgrade()
        {
            tasks.cancel(self.record.id);
        }
    }
}
