use crate::handle::cancelled_error;
use crate::record::{Record, Schedule};
use crate::scheduler::Inner;
use crate::slice::{Slice, SliceEnd, SliceRun};
use crate::{Lane, Progress, Task, TaskHandle, TaskId};
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::oneshot;
use utils::{Result, internal_error, panic_message};
use web_time::Instant;

/// What a running task has: its identity, its progress, cancellation, and
/// the means to start slices and nested tasks.
pub struct TaskContext {
    pub(crate) record: Arc<Record>,
    pub(crate) tasks: Weak<Inner>,
}

impl TaskContext {
    pub fn id(&self) -> TaskId {
        self.record.id
    }

    pub fn name(&self) -> &str {
        &self.record.name
    }

    pub fn progress(&self) -> &Progress {
        &self.record.progress
    }

    /// For long sync chunks, which no `.await` interrupts.
    pub fn is_cancelled(&self) -> bool {
        self.record.is_cancelled()
    }

    /// `Err` once cancelled, so a sync loop writes `task.checkpoint()?`.
    pub fn checkpoint(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(cancelled_error())
        } else {
            Ok(())
        }
    }

    /// Lets a more urgent task take the lane, then continues.
    pub fn yield_now(&self) -> YieldNow {
        YieldNow { yielded: false }
    }

    /// Continues once `duration` has passed, holding no lane meanwhile: the
    /// task is queued again with its ready time moved, so a periodic task is
    /// a loop around one of these.
    pub fn sleep(&self, duration: Duration) -> Sleep {
        Sleep {
            record: self.record.clone(),
            tasks: self.tasks.clone(),
            duration,
            until: None,
        }
    }

    /// Computation on the Cpu lane. Starts now and runs in parallel with
    /// this task; the handle is awaited whenever its result is needed, so a
    /// pipeline keeps several in flight.
    pub fn cpu<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
    ) -> SliceHandle<R> {
        self.slice(Lane::Cpu, |_: &mut ()| work())
    }

    /// Work that waits on the OS - a file, the network - on the Blocking
    /// lane, so no Cpu worker idles through it.
    pub fn blocking<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
    ) -> SliceHandle<R> {
        self.slice(Lane::Blocking, |_: &mut ()| work())
    }

    /// One GPU slice, handed the Gpu lane's resource for its duration only -
    /// a task cannot hold the GPU across an `.await`. `G` is what the lane's
    /// owner passes to `Tasks::poll`; a mismatch is an internal error.
    pub fn gpu<G: 'static, R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut G) -> R + Send + 'static,
    ) -> SliceHandle<R> {
        self.slice(Lane::Gpu, work)
    }

    /// Applies something on the main thread, handed the Main lane's
    /// resource: swapping a compiled function in, updating a texture handle.
    pub fn main<M: 'static, R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut M) -> R + Send + 'static,
    ) -> SliceHandle<R> {
        self.slice(Lane::Main, work)
    }

    /// A task of its own, a child of this one: at least as important as it,
    /// due when it is, shown under it. This task is one of its interests,
    /// withdrawn when this task ends or is cancelled: the child is cancelled
    /// with it unless something else wants it - a handle still held, a
    /// `Dedup` joiner, or itself when it is [`crate::WhenUnwanted::Continue`].
    pub fn spawn<T: Task>(&self, task: T) -> Result<TaskHandle<T::Output>> {
        self.tasks()?
            .spawn_task(task, Some(&self.record), None, None)
    }

    fn slice<G: 'static, R: Send + 'static>(
        &self,
        lane: Lane,
        work: impl FnOnce(&mut G) -> R + Send + 'static,
    ) -> SliceHandle<R> {
        let (sender, receiver) = oneshot::channel::<Result<R>>();
        let Ok(tasks) = self.tasks() else {
            // The registry is gone: the app is shutting down. The receiver
            // sees its sender dropped and answers "cancelled".
            return SliceHandle {
                receiver,
                slice: None,
                tasks: self.tasks.clone(),
            };
        };
        let closure = Box::new(move |run: SliceRun<'_>| {
            let output = if run.cancelled {
                Err(cancelled_error())
            } else {
                // The work's own panic is caught inside, so the lane's scope
                // learns of it; this one catches a panic of the scope's.
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run.scoped(|resource| run_on_resource(lane, resource, work))
                }))
                .unwrap_or_else(|panic| {
                    Err(internal_error!(
                        "the {lane:?} lane's slice scope panicked: {}",
                        panic_message(&*panic)
                    ))
                })
            };
            let _ = sender.send(output);
        });
        let slice = tasks.spawn_slice(&self.record, lane, closure);
        SliceHandle {
            receiver,
            slice: Some(slice),
            tasks: self.tasks.clone(),
        }
    }

    fn tasks(&self) -> Result<Arc<Inner>> {
        self.tasks
            .upgrade()
            .ok_or_else(|| internal_error!("the task system is gone, but a task is still running"))
    }
}

/// A slice's work on the lane's resource, if it is the type the slice asked
/// for, with whether it panicked.
fn run_on_resource<G: 'static, R>(
    lane: Lane,
    resource: &mut dyn Any,
    work: impl FnOnce(&mut G) -> R,
) -> (Result<R>, SliceEnd) {
    let Some(resource) = resource.downcast_mut::<G>() else {
        let error = internal_error!(
            "a slice on the {lane:?} lane asked for a resource of type `{}`, which is not what that lane is polled with",
            std::any::type_name::<G>()
        );
        return (Err(error), SliceEnd::Ran);
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(resource))) {
        Ok(output) => (Ok(output), SliceEnd::Ran),
        Err(panic) => (
            Err(internal_error!(
                "a slice panicked: {}",
                panic_message(&*panic)
            )),
            SliceEnd::Panicked,
        ),
    }
}

/// The result of a slice. Dropping it before the slice answered skips the
/// slice.
pub struct SliceHandle<R> {
    receiver: oneshot::Receiver<Result<R>>,
    /// `None` only when the slice could not be spawned at all.
    slice: Option<Arc<Slice>>,
    tasks: Weak<Inner>,
}

impl<R> Future for SliceHandle<R> {
    type Output = Result<R>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.receiver)
            .poll(cx)
            .map(|received| received.unwrap_or_else(|_| Err(cancelled_error())))
    }
}

impl<R> Drop for SliceHandle<R> {
    fn drop(&mut self) {
        // Whether the slice answered is read off the channel: the common
        // case - awaited, then dropped - must not cancel a slice that is
        // over and wake the whole lane for it.
        let unanswered = matches!(
            self.receiver.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        );
        if unanswered && let Some(slice) = &self.slice {
            slice.cancel();
            // A worker asleep on the lane has to see the cancelled entry.
            if let Some(tasks) = self.tasks.upgrade() {
                tasks.notify_lane(slice.lane);
            }
        }
    }
}

pub struct YieldNow {
    yielded: bool,
}

impl Future for YieldNow {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.yielded {
            Poll::Ready(())
        } else {
            self.yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

/// See [`TaskContext::sleep`].
pub struct Sleep {
    record: Arc<Record>,
    tasks: Weak<Inner>,
    duration: Duration,
    until: Option<Instant>,
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let Some(tasks) = self.tasks.upgrade() else {
            // Shutting down: nothing will poll this again, so it may as well
            // be over.
            return Poll::Ready(());
        };
        let now = tasks.now();
        let duration = self.duration;
        let until = *self.until.get_or_insert(now + duration);
        if now >= until {
            return Poll::Ready(());
        }
        // Queued again with the ready time moved: `pop_ready` skips the
        // entry until then, and a worker sleeps until then too. A poll
        // before the time (a spurious wake) just queues it once more.
        self.record.set_schedule(Schedule {
            ready_at: until,
            deadline_at: self.record.schedule().deadline_at,
        });
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}
