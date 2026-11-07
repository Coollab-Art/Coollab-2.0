//! Change-driven work that runs "soon, but not for every change": autosave,
//! hot-reload. The thing that changes arms the trigger; the trigger owns at
//! most one queued task, moving its ready time as changes keep coming.

use crate::queue::Reschedule;
use crate::record::{FinishHook, Record, Schedule};
use crate::scheduler::Inner;
use crate::{Task, TaskId, TaskState, Tasks};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use utils::{Result, internal_error, lock};
use web_time::Instant;

/// When an armed task runs, relative to the changes that armed it. Debouncing
/// and rate-limiting are different settings: a rate limit alone runs on the
/// *first* change after a quiet period, which for a file being written is a
/// half-written file.
#[derive(Clone, Copy, Debug)]
pub struct Coalesce {
    /// How long nothing must change before the task runs. Zero to run on the
    /// change itself.
    pub settle: Duration,
    /// The least time between two runs.
    pub min_interval: Duration,
    /// Counted from the first change not yet acted on: the task runs by then
    /// whatever else is happening (a file that never stops changing still
    /// reloads), and it is the deadline that promotes it over every family.
    pub max_delay: Duration,
}

impl Coalesce {
    /// `max(last change + settle, last run + min_interval)`, capped at
    /// `first change + max_delay`.
    fn ready_at(
        &self,
        first_arm: Instant,
        last_arm: Instant,
        last_run_finished_at: Option<Instant>,
    ) -> Instant {
        let settled = last_arm + self.settle;
        let spaced = last_run_finished_at.map_or(settled, |finished_at| {
            (finished_at + self.min_interval).max(settled)
        });
        spaced.min(first_arm + self.max_delay)
    }
}

/// Arms a task of type `T`, built by the factory each time one is needed.
/// Cheap to clone, so whatever changes - a file watcher's callback on its
/// own thread - holds one and arms it from there. The factory lives as long
/// as that holder: when the holder is owned by what the factory captures,
/// capture it `Weak`, or the two never drop.
pub struct Trigger<T: Task> {
    inner: Arc<TriggerInner<T>>,
}

impl<T: Task> Clone for Trigger<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

struct TriggerInner<T: Task> {
    tasks: Weak<Inner>,
    coalesce: Coalesce,
    factory: Box<dyn Fn() -> T + Send + Sync>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    last_run_finished_at: Option<Instant>,
    /// The task queued or running now, until the registry reports it over.
    current: Option<Current>,
    /// Changes that arrived once `current` had started, which it cannot
    /// see: a run of their own once it is over.
    rearm: Option<Armed>,
}

/// The changes one run answers: when the first and the last of them
/// arrived, and whether one of them asked to run at once.
#[derive(Clone, Copy)]
struct Armed {
    first_arm: Instant,
    last_arm: Instant,
    force: bool,
}

impl Armed {
    fn new(now: Instant, force: bool) -> Self {
        Self {
            first_arm: now,
            last_arm: now,
            force,
        }
    }

    fn add(&mut self, now: Instant, force: bool) {
        self.last_arm = now;
        self.force |= force;
    }
}

struct Current {
    armed: Armed,
    record: Arc<Record>,
}

impl<T: Task> Trigger<T> {
    pub fn new(
        tasks: &Tasks,
        coalesce: Coalesce,
        factory: impl Fn() -> T + Send + Sync + 'static,
    ) -> Self {
        Self {
            inner: Arc::new(TriggerInner {
                tasks: Arc::downgrade(&tasks.0),
                coalesce,
                factory: Box::new(factory),
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// Something changed: a task will run, when the settings say.
    pub fn arm(&self) -> Result<()> {
        self.inner.arm_now(false)
    }

    /// Runs as soon as a lane picks it up, settings aside: the final save
    /// before quitting. Forced while a run is in progress, the run that
    /// follows it is as prompt.
    pub fn force(&self) -> Result<()> {
        self.inner.arm_now(true)
    }

    /// A run is queued or in progress, or owed to changes a run could not
    /// see.
    pub fn is_armed(&self) -> bool {
        let state = lock(&self.inner.state);
        state.current.is_some() || state.rearm.is_some()
    }

    /// The queued or running task, to look it up in the registry.
    pub fn task(&self) -> Option<TaskId> {
        lock(&self.inner.state)
            .current
            .as_ref()
            .map(|current| current.record.id)
    }
}

impl<T: Task> TriggerInner<T> {
    fn arm_now(self: &Arc<Self>, force: bool) -> Result<()> {
        let tasks = self.tasks()?;
        self.arm(&tasks, Armed::new(tasks.now(), force))
    }

    /// Folds `armed` into the task that will answer it: the queued one if it
    /// has not started (its ready time moves), the next one if it has
    /// (the running task cannot see the change), a new one if there is none.
    /// Which of the three is settled under the lane's lock, so a task
    /// popped by a worker this very instant counts as started and the
    /// change is never folded into a schedule nobody reads any more
    /// (`192-Task System.md`).
    fn arm(self: &Arc<Self>, tasks: &Arc<Inner>, mut armed: Armed) -> Result<()> {
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        let last_run_finished_at = state.last_run_finished_at;
        if let Some(current) = &mut state.current {
            let mut folded = current.armed;
            folded.add(armed.last_arm, armed.force);
            match tasks.reschedule(&current.record, self.schedule(folded, last_run_finished_at)) {
                Reschedule::Moved => {
                    current.armed = folded;
                    return Ok(());
                }
                Reschedule::Started => {
                    match &mut state.rearm {
                        Some(rearm) => rearm.add(armed.last_arm, armed.force),
                        None => state.rearm = Some(armed),
                    }
                    return Ok(());
                }
                // Over, but its finish hook has not reported yet: the next
                // task is spawned here, and the hook finds it in place.
                Reschedule::Finished => {}
            }
        }
        if let Some(rearm) = state.rearm.take() {
            armed.first_arm = rearm.first_arm;
            armed.force |= rearm.force;
        }
        let on_finish: FinishHook = {
            let trigger = Arc::downgrade(self);
            Box::new(move |record: &Record| {
                if let Some(trigger) = trigger.upgrade() {
                    trigger.on_finished(record);
                }
            })
        };
        let handle = tasks.spawn_task(
            (self.factory)(),
            None,
            Some(self.schedule(armed, last_run_finished_at)),
            Some(on_finish),
        )?;
        state.current = Some(Current {
            armed,
            record: handle.record().clone(),
        });
        // The trigger, not a handle, is what keeps the task.
        handle.detach();
        Ok(())
    }

    fn schedule(&self, armed: Armed, last_run_finished_at: Option<Instant>) -> Schedule {
        Schedule {
            ready_at: if armed.force {
                armed.last_arm
            } else {
                self.coalesce
                    .ready_at(armed.first_arm, armed.last_arm, last_run_finished_at)
            },
            deadline_at: Some(armed.first_arm + self.coalesce.max_delay),
        }
    }

    /// From the registry, once it has forgotten the task - however the run
    /// ended, and even if it never started.
    fn on_finished(self: &Arc<Self>, record: &Record) {
        let Ok(tasks) = self.tasks() else {
            return;
        };
        let rearm = {
            let mut state = lock(&self.state);
            if state
                .current
                .as_ref()
                .is_some_and(|current| current.record.id == record.id)
            {
                state.current = None;
            }
            // A cancelled run was cut off, before it started or in the
            // middle of its work: nothing to space the next run from.
            if record.state() != TaskState::Cancelled {
                state.last_run_finished_at = Some(tasks.now());
            }
            state.rearm.take()
        };
        match rearm {
            // Nowhere to report a refusal from inside the finishing task;
            // the next change arms again anyway.
            Some(rearm) => {
                let _ = self.arm(&tasks, rearm);
            }
            // A task spawned while this one was finishing was spaced from
            // the run before; now that this one is counted, space it again.
            None => {
                let state = lock(&self.state);
                if let Some(current) = &state.current {
                    tasks.reschedule(
                        &current.record,
                        self.schedule(current.armed, state.last_run_finished_at),
                    );
                }
            }
        }
    }

    fn tasks(&self) -> Result<Arc<Inner>> {
        self.tasks
            .upgrade()
            .ok_or_else(|| internal_error!("the task system is gone, but a trigger was armed"))
    }
}
