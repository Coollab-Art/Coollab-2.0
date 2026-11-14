//! Spawning: a task's policy and key, the future that wraps its `run` with
//! cancellation and panic handling, and queuing a slice.

use super::{Inner, KeyedEntry};
use crate::handle::{Origin, Shared, cancelled_error, is_cancelled};
use crate::queue::{Entry, SliceWork};
use crate::record::{FinishHook, Interest, Policy, Record, Schedule};
use crate::slice::Slice;
use crate::{InPerform, KeyPolicy, Lane, Task, TaskContext, TaskHandle, TaskState};
use async_task::Runnable;
use std::any::TypeId;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Poll;
use utils::{Error, Result, internal_error, lock, panic_message, user_error};
use web_time::Instant;

/// The state a task's output puts it in, and the error to show for it. A
/// cancellation that is not the task's own - `cancelled` is its record's
/// flag - came from something it awaited, a child or a slice, passed on with
/// `?`: nobody cancelled the task, it failed for want of that work.
pub(crate) fn outcome_of<T>(output: &Result<T>, cancelled: bool) -> (TaskState, Option<Error>) {
    match output {
        Ok(_) => (TaskState::Done, None),
        Err(error) if is_cancelled(error) && cancelled => {
            (TaskState::Cancelled, Some(error.clone()))
        }
        Err(error) if is_cancelled(error) => (
            TaskState::Failed,
            Some(error.clone().context("work it awaited was cancelled")),
        ),
        Err(error) => (TaskState::Failed, Some(error.clone())),
    }
}

impl Inner {
    /// `schedule` and `on_finish` are a trigger's: when its task may run,
    /// and how it learns the run is over.
    pub(crate) fn spawn_task<T: Task>(
        self: &Arc<Self>,
        task: T,
        parent: Option<&Arc<Record>>,
        schedule: Option<Schedule>,
        on_finish: Option<FinishHook>,
    ) -> Result<TaskHandle<T::Output>> {
        if self.shutdown.load(Ordering::Relaxed) {
            return Err(user_error!(
                "{} cannot start: the task system is shutting down",
                task.name()
            ));
        }
        let now = self.now();
        let key = task.key();
        let policy = Policy {
            family: task.family(),
            lane: task.lane(),
            when_unwanted: task.when_unwanted(),
            visibility: task.visibility(),
            in_perform: task.in_perform(),
            on_quit: task.on_app_quit(),
            user_cancel: task.user_cancel(),
            key: key.as_ref().map(|(key, _)| key.clone()),
            kind: kind_of::<T>(),
        };
        if self.is_perform() && policy.in_perform == InPerform::Refuse {
            return Err(user_error!(
                "{} cannot start while in Perform mode - leave Perform mode first",
                task.name()
            ));
        }
        // The keyed map stays locked from the lookup to the insertion, so two
        // spawns of one key from two threads cannot both miss and both run.
        let mut keyed = key
            .as_ref()
            .map(|(key, policy)| ((TypeId::of::<T::Output>(), key.clone()), *policy))
            .map(|(map_key, policy)| (map_key, policy, lock(&self.keyed)));
        let mut superseded = None;
        if let Some((map_key, key_policy, keyed)) = &keyed
            && let Some(live) = keyed
                .get(map_key)
                .filter(|entry| !entry.record.is_finished() && !entry.record.is_cancelled())
        {
            match key_policy {
                KeyPolicy::Dedup => {
                    let shared = live
                        .shared
                        .clone()
                        .downcast::<Shared<T::Output>>()
                        .map_err(|_| {
                            internal_error!(
                                "a keyed task's output is not the type its key was registered with"
                            )
                        })?;
                    return Ok(TaskHandle::new(
                        shared,
                        live.record.clone(),
                        Arc::downgrade(self),
                        Origin::Join,
                    ));
                }
                KeyPolicy::Supersede => superseded = Some(live.record.clone()),
            }
        }
        let schedule = schedule.unwrap_or(Schedule {
            ready_at: now,
            deadline_at: task.deadline().map(|deadline| now + deadline),
        });
        let record = Arc::new(Record::new(
            self.next_id(),
            task.name(),
            format!("{task:?}"),
            parent.cloned(),
            policy,
            schedule,
            now,
        ));
        let shared = Arc::new(Shared::<T::Output>::default());
        if let Some(on_finish) = on_finish {
            record.set_on_finish(on_finish);
        }
        // Registered before it can run, so a task that finishes at once is
        // found by the finish.
        lock(&self.live).insert(record.id, record.clone());
        if let Some(parent) = parent {
            parent.add_child(record.id);
        }
        if let Some((map_key, _, keyed)) = &mut keyed {
            keyed.insert(
                map_key.clone(),
                KeyedEntry {
                    record: record.clone(),
                    shared: shared.clone(),
                },
            );
        }
        drop(keyed);
        // A cancel landing between the record's creation (which read the
        // flag) and the child's listing missed it: withdraw here what that
        // cascade would have. Idempotent, so seeing it twice is fine. After
        // the keyed map's lock, which `withdraw` takes.
        if parent.is_some_and(|parent| parent.is_cancelled()) {
            self.withdraw(&record, Interest::Parent);
        }
        if let Some(superseded) = superseded {
            self.cancel(superseded.id);
        }
        let inner = Arc::downgrade(self);
        let context = TaskContext {
            record: record.clone(),
            tasks: inner.clone(),
        };
        let future = {
            let record = record.clone();
            let shared = shared.clone();
            let inner = inner.clone();
            async move {
                let mut run = pin!(task.run(context));
                // Stops at the next poll once cancelled, and turns a panic
                // into a failure rather than taking the worker down.
                let output = std::future::poll_fn(|cx| {
                    if record.store_waker_unless_cancelled(cx.waker()) {
                        return Poll::Ready(Err(cancelled_error()));
                    }
                    let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run.as_mut().poll(cx)
                    }));
                    match polled {
                        Ok(poll) => poll,
                        Err(panic) => Poll::Ready(Err(internal_error!(
                            "the task panicked: {}",
                            panic_message(&*panic)
                        ))),
                    }
                })
                .await;
                let (state, error) = outcome_of(&output, record.is_cancelled());
                match inner.upgrade() {
                    Some(inner) => {
                        inner.finish_delivering(&record, state, error, || shared.set(output));
                    }
                    // Shutting down: nobody reads the registry any more.
                    None => {
                        shared.set(output);
                        record.finish(state, error, Instant::now());
                    }
                }
            }
        };
        let (runnable, async_task) = async_task::Builder::new().metadata(record.clone()).spawn(
            move |_| future,
            move |runnable: Runnable<Arc<Record>>| {
                match inner.upgrade() {
                    Some(inner) => inner.enqueue_future(runnable),
                    // The registry is gone: the runnable drops, and the
                    // future with it. Its record's waker would keep the
                    // allocation - and so the record - alive forever.
                    None => Entry::Future(runnable).discard(),
                }
            },
        );
        // The handle, not `async-task`'s `Task`, is what cancels: through the
        // record's flag, which also reaches a task nobody holds a handle to.
        async_task.detach();
        runnable.schedule();
        self.report_spawned(&record);
        Ok(TaskHandle::new(
            shared,
            record,
            Arc::downgrade(self),
            Origin::Spawn,
        ))
    }

    /// Queues `work` on `lane` as a slice of `task`, which it lives on until
    /// it ran.
    pub(crate) fn spawn_slice(
        &self,
        task: &Arc<Record>,
        lane: Lane,
        work: SliceWork,
    ) -> Arc<Slice> {
        let slice = task.add_slice(lane, self.now());
        self.enqueue(Entry::Slice {
            task: task.clone(),
            slice: slice.clone(),
            work,
        });
        slice
    }
}

/// `T`'s name without its module path or generics: `PreviewCompile`
/// (`232-Timing Scopes.md`).
fn kind_of<T>() -> &'static str {
    let name = std::any::type_name::<T>();
    let name = name.split('<').next().unwrap_or(name);
    name.rsplit("::").next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::kind_of;

    #[test]
    fn a_kind_drops_the_module_path_and_the_generics() {
        struct Compile;
        assert_eq!(kind_of::<Compile>(), "Compile");
        assert_eq!(kind_of::<std::collections::HashMap<String, Vec<u8>>>(), "HashMap");
    }
}
