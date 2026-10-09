//! Change-driven work that runs "soon, but not for every change": autosave,
//! hot-reload. The thing that changes arms the trigger; the trigger owns at
//! most one queued task, moving its ready time as changes keep coming.

use crate::record::{Record, Schedule};
use crate::scheduler::Inner;
use crate::{
    Family, HandleDrop, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskId, TaskKey,
    Tasks, Visibility,
};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use utils::lock;
use utils::{Result, internal};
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
pub struct Trigger<T: Task> {
    inner: Arc<TriggerInner<T>>,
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
    /// The queued task, not started yet.
    pending: Option<Pending>,
    running: Option<TaskId>,
    /// Armed while the task ran: the changes it did not see want a run of
    /// their own once it finishes.
    rearm_when_done: bool,
}

struct Pending {
    first_arm: Instant,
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
        self.inner.arm(false)
    }

    /// Runs as soon as a lane picks it up, settings aside: the final save
    /// before quitting.
    pub fn force(&self) -> Result<()> {
        self.inner.arm(true)
    }

    /// A run is queued or in progress.
    pub fn is_armed(&self) -> bool {
        let state = lock(&self.inner.state);
        state.live_pending().is_some() || state.running.is_some() || state.rearm_when_done
    }

    /// The queued or running task, to look it up in the registry.
    pub fn task(&self) -> Option<TaskId> {
        let state = lock(&self.inner.state);
        state
            .running
            .or_else(|| state.live_pending().map(|pending| pending.record.id))
    }
}

impl State {
    /// The queued task, unless it was cancelled before it could start (from
    /// the monitor, or by Perform mode), in which case the next arm spawns
    /// a new one.
    fn live_pending(&self) -> Option<&Pending> {
        self.pending
            .as_ref()
            .filter(|pending| !pending.record.is_finished())
    }
}

impl<T: Task> TriggerInner<T> {
    fn arm(self: &Arc<Self>, force: bool) -> Result<()> {
        let tasks = self
            .tasks
            .upgrade()
            .ok_or_else(|| internal!("the task system is gone, but a trigger was armed"))?;
        let now = tasks.now();
        let mut state = lock(&self.state);
        if state.running.is_some() {
            state.rearm_when_done = true;
            return Ok(());
        }
        let last_run_finished_at = state.last_run_finished_at;
        let schedule = |first_arm: Instant| Schedule {
            ready_at: if force {
                now
            } else {
                self.coalesce.ready_at(first_arm, now, last_run_finished_at)
            },
            deadline_at: Some(first_arm + self.coalesce.max_delay),
        };
        if let Some(pending) = state.live_pending() {
            pending.record.set_schedule(schedule(pending.first_arm));
            tasks.notify_lane(pending.record.lane());
            return Ok(());
        }
        let first_arm = now;
        let handle = tasks.spawn_task(
            Triggered {
                task: (self.factory)(),
                trigger: Arc::downgrade(self),
            },
            None,
            Some(schedule(first_arm)),
        )?;
        state.pending = Some(Pending {
            first_arm,
            record: handle.record().clone(),
        });
        // The trigger, not a handle, is what keeps the task.
        handle.detach();
        Ok(())
    }

    fn on_started(self: &Arc<Self>, id: TaskId) -> Running<T> {
        let mut state = lock(&self.state);
        state.pending = None;
        state.running = Some(id);
        Running {
            trigger: Arc::downgrade(self),
        }
    }

    /// Whatever ended the run: `Running`'s drop, so a cancelled or panicked
    /// run reports too. Called from `run` itself, it would be skipped
    /// exactly then, and the trigger would believe it running forever -
    /// every later arm only setting `rearm_when_done`.
    fn on_finished(self: &Arc<Self>) {
        let rearm = {
            let mut state = lock(&self.state);
            state.running = None;
            state.last_run_finished_at = self.tasks.upgrade().map(|tasks| tasks.now());
            std::mem::take(&mut state.rearm_when_done)
        };
        if rearm {
            // Nowhere to report a refusal from inside the finishing task; the
            // next change arms again anyway.
            let _ = self.arm(false);
        }
    }
}

/// The task a trigger spawns: the factory's, with the trigger told when it
/// starts and finishes.
struct Triggered<T: Task> {
    task: T,
    trigger: Weak<TriggerInner<T>>,
}

impl<T: Task> std::fmt::Debug for Triggered<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.task, formatter)
    }
}

impl<T: Task> Task for Triggered<T> {
    type Output = T::Output;

    fn name(&self) -> String {
        self.task.name()
    }

    fn family(&self) -> Family {
        self.task.family()
    }

    fn lane(&self) -> Lane {
        self.task.lane()
    }

    fn deadline(&self) -> Option<Duration> {
        self.task.deadline()
    }

    fn on_handle_drop(&self) -> HandleDrop {
        self.task.on_handle_drop()
    }

    fn visibility(&self) -> Visibility {
        self.task.visibility()
    }

    fn in_perform(&self) -> InPerform {
        self.task.in_perform()
    }

    fn on_app_quit(&self) -> OnQuit {
        self.task.on_app_quit()
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        self.task.key()
    }

    async fn run(self, task: TaskContext) -> Result<Self::Output> {
        let _running = self
            .trigger
            .upgrade()
            .map(|trigger| trigger.on_started(task.id()));
        self.task.run(task).await
    }
}

/// Held by a triggered task's `run` while it runs; its drop is what tells
/// the trigger the run is over, however it ended.
struct Running<T: Task> {
    trigger: Weak<TriggerInner<T>>,
}

impl<T: Task> Drop for Running<T> {
    fn drop(&mut self) {
        if let Some(trigger) = self.trigger.upgrade() {
            trigger.on_finished();
        }
    }
}
