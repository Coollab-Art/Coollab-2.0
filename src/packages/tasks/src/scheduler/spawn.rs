//! Spawning: a task's policy and key, the future that wraps its `run` with
//! cancellation and panic handling, and a slice's closure.

use super::{Inner, KeyedEntry};
use crate::context::panic_message;
use crate::handle::{Shared, cancelled_error, is_cancelled};
use crate::queue::{Entry, Work};
use crate::record::{Kind, Policy, Record, Schedule};
use crate::{
    Family, HandleDrop, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle,
    TaskState, Visibility,
};
use async_task::Runnable;
use std::any::{Any, TypeId};
use std::pin::pin;
use std::sync::Arc;
use std::task::Poll;
use utils::{Result, internal, lock};
use web_time::Instant;

/// How a slice's closure ended, for its record.
pub(crate) struct SliceOutcome {
    pub state: TaskState,
    pub error: Option<String>,
}

/// A slice's closure as the context builds it: answers its own handle, and
/// reports how it ended for the record.
pub(crate) type SliceRun = Box<dyn FnOnce(&mut dyn Any) -> SliceOutcome + Send>;

/// A slice as the context hands it over: where it runs, and what runs.
pub(crate) struct SliceSpec {
    pub lane: Lane,
    pub run: SliceRun,
}

/// The state a task's output puts it in, and the error to show for it.
pub(crate) fn outcome_of<T>(output: &Result<T>) -> (TaskState, Option<String>) {
    match output {
        Ok(_) => (TaskState::Done, None),
        Err(error) if is_cancelled(error) => (TaskState::Cancelled, Some(error.to_string())),
        Err(error) => (TaskState::Failed, Some(error.to_string())),
    }
}

impl Inner {
    pub(crate) fn spawn_task<T: Task>(
        self: &Arc<Self>,
        task: T,
        parent: Option<&Arc<Record>>,
        schedule: Option<Schedule>,
    ) -> Result<TaskHandle<T::Output>> {
        let now = self.now();
        let key = task.key();
        let policy = Policy {
            family: task.family(),
            lane: task.lane(),
            handle_drop: task.on_handle_drop(),
            visibility: task.visibility(),
            in_perform: task.in_perform(),
            on_quit: task.on_app_quit(),
            key: key.as_ref().map(|(key, _)| key.clone()),
        };
        if self.is_perform() && policy.in_perform == InPerform::Refuse {
            return Err(format!(
                "{} cannot start while in Perform mode - leave Perform mode first",
                task.name()
            )
            .into());
        }
        let map_key = key
            .as_ref()
            .map(|(key, _)| (TypeId::of::<T::Output>(), key.clone()));
        if let (Some(map_key), Some((_, key_policy))) = (&map_key, &key)
            && let Some(live) = self.live_keyed(map_key)
        {
            match key_policy {
                KeyPolicy::Dedup => {
                    let shared = live.shared.downcast::<Shared<T::Output>>().map_err(|_| {
                        internal!(
                            "a keyed task's output is not the type its key was registered with"
                        )
                    })?;
                    return Ok(TaskHandle::new(
                        shared,
                        live.record,
                        Arc::downgrade(self),
                        false,
                    ));
                }
                KeyPolicy::Supersede => self.cancel(live.record.id),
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
            Kind::Task,
            parent.cloned(),
            policy,
            schedule,
            now,
        ));
        let shared = Arc::new(Shared::<T::Output>::default());
        // Registered before it can run, so a task that finishes at once is
        // found by the finish.
        lock(&self.live).insert(record.id, record.clone());
        if let Some(parent) = parent {
            parent.add_child(record.id);
        }
        if let Some(map_key) = map_key {
            lock(&self.keyed).insert(
                map_key,
                KeyedEntry {
                    record: record.clone(),
                    shared: shared.clone(),
                },
            );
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
                    if record.is_cancelled() {
                        return Poll::Ready(Err(cancelled_error()));
                    }
                    record.store_waker(cx.waker());
                    let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run.as_mut().poll(cx)
                    }));
                    match polled {
                        Ok(poll) => poll,
                        Err(panic) => Poll::Ready(Err(internal!(
                            "the task panicked: {}",
                            panic_message(&*panic)
                        ))),
                    }
                })
                .await;
                let (state, error) = outcome_of(&output);
                shared.set(output);
                match inner.upgrade() {
                    Some(inner) => inner.finish(&record, state, error),
                    // Shutting down: nobody reads the registry any more.
                    None => record.finish(state, error, Instant::now()),
                }
            }
        };
        let (runnable, async_task) = async_task::Builder::new().metadata(record.clone()).spawn(
            move |_| future,
            move |runnable: Runnable<Arc<Record>>| {
                if let Some(inner) = inner.upgrade() {
                    inner.enqueue_future(runnable);
                }
                // Else the registry is gone and the runnable drops, which
                // drops the future.
            },
        );
        // The handle, not `async-task`'s `Task`, is what cancels: through the
        // record's flag, which also reaches a task nobody holds a handle to.
        async_task.detach();
        runnable.schedule();
        Ok(TaskHandle::new(shared, record, Arc::downgrade(self), true))
    }

    pub(crate) fn spawn_slice(
        self: &Arc<Self>,
        parent: &Arc<Record>,
        spec: SliceSpec,
    ) -> Arc<Record> {
        let now = self.now();
        let record = Arc::new(Record::new(
            self.next_id(),
            parent.name.clone(),
            format!("slice on the {:?} lane", spec.lane),
            Kind::Slice,
            Some(parent.clone()),
            // Family, deadline and Perform policy are read through the parent.
            Policy {
                family: Family::Background,
                lane: spec.lane,
                handle_drop: HandleDrop::Cancel,
                visibility: Visibility::Invisible,
                in_perform: InPerform::Continue,
                on_quit: OnQuit::Cancel,
                key: None,
            },
            Schedule {
                ready_at: now,
                deadline_at: parent.schedule().deadline_at,
            },
            now,
        ));
        lock(&self.live).insert(record.id, record.clone());
        parent.add_child(record.id);
        let inner = Arc::downgrade(self);
        let finishing = record.clone();
        let run = spec.run;
        let work: crate::queue::SliceWork = Box::new(move |resource: &mut dyn Any| {
            let outcome = run(resource);
            if let Some(inner) = inner.upgrade() {
                inner.finish(&finishing, outcome.state, outcome.error);
            }
        });
        self.enqueue(Entry {
            record: record.clone(),
            work: Work::Slice(work),
        });
        record
    }
}
