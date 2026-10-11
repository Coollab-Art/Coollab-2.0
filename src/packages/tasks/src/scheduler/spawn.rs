//! Spawning: a task's policy and key, the future that wraps its `run` with
//! cancellation and panic handling, and a slice's closure.

use super::{Inner, KeyedEntry};
use crate::context::panic_message;
use crate::handle::{Origin, Shared, cancelled_error, is_cancelled};
use crate::queue::{Entry, Work};
use crate::record::{FinishHook, Interest, Kind, Policy, Record, Schedule};
use crate::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskState,
    UserCancel, Visibility, WhenUnwanted,
};
use async_task::Runnable;
use std::any::{Any, TypeId};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Poll;
use utils::{Result, internal, lock};
use web_time::Instant;

/// How a slice's closure ended, for its record.
pub(crate) struct SliceOutcome {
    pub state: TaskState,
    pub error: Option<String>,
}

/// A slice's closure as the context builds it, handed its own record so it
/// can see its cancellation: answers its own handle, and reports how it
/// ended for the record.
pub(crate) type SliceRun = Box<dyn FnOnce(&Record, &mut dyn Any) -> SliceOutcome + Send>;

/// A slice as the context hands it over: where it runs, and what runs.
pub(crate) struct SliceSpec {
    pub lane: Lane,
    pub run: SliceRun,
}

/// The state a task's output puts it in, and the error to show for it. A
/// cancellation that is not the task's own - `cancelled` is its record's
/// flag - came from something it awaited, a child or a slice, passed on with
/// `?`: nobody cancelled the task, it failed for want of that work.
pub(crate) fn outcome_of<T>(output: &Result<T>, cancelled: bool) -> (TaskState, Option<String>) {
    match output {
        Ok(_) => (TaskState::Done, None),
        Err(error) if is_cancelled(error) && cancelled => {
            (TaskState::Cancelled, Some(error.to_string()))
        }
        Err(error) if is_cancelled(error) => (
            TaskState::Failed,
            Some(format!("work it awaited was cancelled ({error})")),
        ),
        Err(error) => (TaskState::Failed, Some(error.to_string())),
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
            return Err(format!(
                "{} cannot start: the task system is shutting down",
                task.name()
            )
            .into());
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
        };
        if self.is_perform() && policy.in_perform == InPerform::Refuse {
            return Err(format!(
                "{} cannot start while in Perform mode - leave Perform mode first",
                task.name()
            )
            .into());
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
                            internal!(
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
            Kind::Task,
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
            // A cancel landing between the record's creation (which read
            // the flag) and the child's listing missed it: withdraw here
            // what that cascade would have. Idempotent, so seeing it twice
            // is fine.
            if parent.is_cancelled() {
                record.withdraw_interest(Interest::Parent);
            }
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
                        Err(panic) => Poll::Ready(Err(internal!(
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
                    None => {
                        runnable.metadata().set_state_if_live(TaskState::Cancelled);
                        runnable.metadata().forget_waker();
                    }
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
                when_unwanted: WhenUnwanted::Cancel,
                visibility: Visibility::Invisible,
                in_perform: InPerform::Continue,
                on_quit: OnQuit::Cancel,
                user_cancel: UserCancel::Refused {
                    why: "A slice is part of its task's work: cancel the task, which cancels its slices"
                        .to_owned(),
                },
                key: None,
            },
            Schedule {
                ready_at: now,
                deadline_at: None,
            },
            now,
        ));
        lock(&self.live).insert(record.id, record.clone());
        parent.add_child(record.id);
        // Born into a cancelled task: the cascade already ran.
        if parent.is_cancelled() {
            record.cancel();
        }
        let inner = Arc::downgrade(self);
        let finishing = record.clone();
        let run = spec.run;
        let work: crate::queue::SliceWork = Box::new(move |resource: &mut dyn Any| {
            let outcome = run(&finishing, resource);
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
