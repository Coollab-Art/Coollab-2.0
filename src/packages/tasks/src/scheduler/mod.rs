//! The scheduler and registry behind [`Tasks`]: the public API and the
//! registry's bookkeeping live here, spawning a task or a slice in `spawn`,
//! running the lanes and their workers in `run`.

mod run;
mod spawn;

pub(crate) use run::current_record;

use crate::queue::{Lanes, Reschedule};
use crate::record::{Interest, Record, Schedule};
use crate::statistics::{KindStatistics, TaskStatistics};
use crate::{
    Family, InPerform, Lane, OnQuit, Task, TaskHandle, TaskId, TaskInfo, TaskKey, TaskState,
};
use std::any::{Any, TypeId};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use utils::{Error, OptionExt, Result, lock};
use web_time::Instant;

/// How many threads each pool gets. Only native builds have pools: in a
/// browser the app polls every lane from its main thread.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub cpu_workers: usize,
    pub blocking_workers: usize,
    /// In bytes, for every worker; `None` for the platform's default. For
    /// work that recurses deeply, like naga's GLSL frontend.
    pub worker_stack_size: Option<usize>,
}

impl Default for Config {
    fn default() -> Self {
        // One core is left to the UI thread and the live render.
        let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
        Self {
            cpu_workers: cores.saturating_sub(1).max(1),
            blocking_workers: 2,
            worker_stack_size: None,
        }
    }
}

/// How much of a lane one `Tasks::poll` runs.
#[derive(Clone, Copy, Debug)]
pub enum Budget {
    /// Stops once this much time has passed. Always runs at least one entry,
    /// so a tiny budget cannot starve the lane.
    Time(Duration),
    /// At most this many entries.
    Count(usize),
    /// Everything that was queued when the poll began, ready or not; what the
    /// poll itself queues (a slice, a task that yielded) waits for the next
    /// one, so a task yielding in a loop cannot keep the lane forever
    /// (`192-Task System.md`).
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollOutcome {
    /// Each entry the poll ran, in order.
    pub ran: Vec<RanEntry>,
    /// Entries still queued, ready or not.
    pub remaining: usize,
}

/// A slice, or a poll of a task's future, that a lane's poll ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RanEntry {
    /// The kind of its task (`Task::kind`).
    pub kind: &'static str,
    /// On the wall clock, whatever clock the scheduler was built with: what
    /// it took from the thread that polled the lane.
    pub took: Duration,
}

/// What closing the app has to do, from every live task's `OnQuit`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TasksToHandleBeforeQuitting {
    pub cancel: Vec<TaskId>,
    /// With what closing now would lose, to put in the one question asked.
    pub ask: Vec<(TaskId, String)>,
    pub finish: Vec<TaskId>,
}

/// Where "now" comes from. Injected so tests and tools drive time by hand.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// Why the wake hook is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// The lane got work, which only its owner's poll will run.
    LaneGotWork(Lane),
    /// A task ended, so a frame reading `TaskHandle::try_end` has an answer.
    TaskEnded,
}

type WakeHook = Box<dyn Fn(Wake) + Send + Sync>;
type EventHook = Box<dyn Fn(TaskInfo) + Send + Sync>;

/// Finished tasks kept for the monitor.
pub(crate) const FINISHED_KEPT: usize = 100;

struct KeyedEntry {
    record: Arc<Record>,
    /// An `Arc<Shared<T>>`, type-erased. The map is keyed by `T` too, so the
    /// downcast back cannot fail.
    shared: Arc<dyn Any + Send + Sync>,
}

pub(crate) struct Inner {
    lanes: Arc<Lanes>,
    live: Mutex<HashMap<TaskId, Arc<Record>>>,
    /// The records themselves, snapshotted on read: a task finishes *inside*
    /// its last poll, so a snapshot taken at the finish would miss that
    /// poll's timing - for a one-poll task like a compile, all of it.
    finished: Mutex<VecDeque<Arc<Record>>>,
    /// Tasks that failed with nobody to read their output - no handle held,
    /// no task awaiting them - until the app takes them to show.
    unread_failures: Mutex<VecDeque<TaskInfo>>,
    /// What the tasks of each kind took, folded in as each ends.
    statistics: Mutex<TaskStatistics>,
    /// Lock order: taken before a record's interests (a joiner becomes one,
    /// and `withdraw` reads them, under it), never after. Never held across
    /// `withdraw` or `cancel`, which take it again.
    keyed: Mutex<HashMap<(TypeId, TaskKey), KeyedEntry>>,
    next_id: AtomicU64,
    /// Told whenever a lane gets work and whenever a task ends, so the app
    /// can request a frame for the lanes it polls and for the ends it reads.
    wake_hook: OnceLock<WakeHook>,
    /// Told when a task is spawned and when it ends, for clients following
    /// the registry from outside (`GET /events`).
    event_hook: OnceLock<EventHook>,
    perform: AtomicBool,
    shutdown: AtomicBool,
    clock: Clock,
    #[cfg(not(target_arch = "wasm32"))]
    workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

/// The task system: spawns tasks, runs the lanes, keeps the registry. Cheap
/// to clone; everything inside a task holds it weakly, so dropping the last
/// `Tasks` ends the system.
#[derive(Clone)]
pub struct Tasks(pub(crate) Arc<Inner>);

impl Tasks {
    /// On wasm it starts no workers: the app polls the Cpu and Blocking lanes
    /// from its main thread too, with `&mut ()` as their resource.
    pub fn new(config: Config) -> Result<Self> {
        Self::with_clock(config, Arc::new(Instant::now))
    }

    /// With a clock of your own, to drive time by hand (tests).
    pub fn with_clock(config: Config, clock: Clock) -> Result<Self> {
        let inner = Arc::new(Inner {
            lanes: Arc::new(Lanes::default()),
            live: Mutex::new(HashMap::new()),
            finished: Mutex::new(VecDeque::new()),
            unread_failures: Mutex::new(VecDeque::new()),
            statistics: Mutex::default(),
            keyed: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            wake_hook: OnceLock::new(),
            event_hook: OnceLock::new(),
            perform: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            clock,
            #[cfg(not(target_arch = "wasm32"))]
            workers: Mutex::new(Vec::new()),
        });
        #[cfg(not(target_arch = "wasm32"))]
        inner.start_workers(config)?;
        #[cfg(target_arch = "wasm32")]
        let _ = config;
        Ok(Self(inner))
    }

    pub fn spawn<T: Task>(&self, task: T) -> Result<TaskHandle<T::Output>> {
        self.0.spawn_task(task, None, None, None)
    }

    /// Runs what is ready on `lane`, within `budget`, handing `resource` to
    /// its slices. The owner of the Main and Gpu lanes calls this each frame;
    /// in a browser, every lane's owner is the main thread.
    pub fn poll(&self, lane: Lane, resource: &mut dyn Any, budget: Budget) -> PollOutcome {
        self.0.poll(lane, resource, budget)
    }

    /// Called, from any thread, whenever a lane gets work and whenever a task
    /// ends. The editor requests a repaint for the Main and Gpu lanes, which
    /// only its frame polls, and for every end, which its frame reads with
    /// `try_end`. Set once; a second hook is ignored.
    pub fn set_wake_hook(&self, hook: impl Fn(Wake) + Send + Sync + 'static) {
        let _ = self.0.wake_hook.set(Box::new(hook));
    }

    /// Called, from whichever thread it happens on, with a snapshot of a
    /// task as it is spawned (`Queued`) and as it ends (`Done`, `Failed` or
    /// `Cancelled`). What a client's event stream is fed from. That thread
    /// may be a worker inside the task's last poll, so keep the hook to a
    /// send. Set once; a second hook is ignored.
    pub fn set_event_hook(&self, hook: impl Fn(TaskInfo) + Send + Sync + 'static) {
        let _ = self.0.event_hook.set(Box::new(hook));
    }

    /// Wraps every slice `lane` runs: `scope` is handed the lane's resource
    /// and the slice, and runs the slice on it. An `Err` it returns becomes
    /// the slice's output, so an error the scope catches around the slice
    /// fails that slice's task (`192-Task System.md`). Set once per lane,
    /// before the lane runs a slice; a second scope is ignored.
    pub fn set_slice_scope<R: 'static>(
        &self,
        lane: Lane,
        scope: impl Fn(&mut R, &mut dyn FnMut(&mut R)) -> Result<()> + Send + Sync + 'static,
    ) {
        self.0.lanes.get(lane).set_scope(Box::new(
            move |resource: &mut dyn Any, slice: &mut dyn FnMut(&mut dyn Any)| {
                let resource = resource.downcast_mut::<R>().with_internal_context(|| {
                    format!(
                        "the {lane:?} lane's slice scope takes a `{}`, which is not what the lane is polled with",
                        std::any::type_name::<R>()
                    )
                })?;
                scope(resource, &mut |resource: &mut R| slice(resource))
            },
        ));
    }

    /// Entering Perform cancels every started `InPerform::Hold` task and
    /// holds the ones that never ran; leaving it releases them. Tasks that `Refuse`
    /// are the caller's to deal with before entering, from the snapshot.
    pub fn set_perform(&self, on: bool) {
        self.0.set_perform(on);
    }

    pub fn is_perform(&self) -> bool {
        self.0.is_perform()
    }

    /// A force cancel. Its queued slices are skipped; a running one is a
    /// sync closure nothing interrupts, so it finishes.
    pub fn cancel(&self, id: TaskId) {
        self.0.cancel(id);
    }

    /// The clock this scheduler was built with (`with_clock`) jumped ahead:
    /// the lanes look again at what is due, rather than at the end of a wait
    /// measured on the clock as it was.
    pub fn clock_moved(&self) {
        for lane in Lane::ALL {
            self.0.notify_lane(lane);
        }
    }

    /// The time on this scheduler's clock: what a task's `sleep` measures.
    pub fn now(&self) -> Instant {
        self.0.now()
    }

    /// Keeps the task queued without running it, whatever its priority, and
    /// its queued slices with it.
    pub fn pause(&self, id: TaskId) {
        self.0.with_live(id, |record| record.set_paused(true));
    }

    pub fn resume(&self, id: TaskId) {
        self.0.with_live(id, |record| record.set_paused(false));
    }

    /// The debug monitor's override of a task's declared family; `None`
    /// restores the declaration.
    pub fn set_family_override(&self, id: TaskId, family: Option<Family>) {
        self.0
            .with_live(id, |record| record.set_family_override(family));
    }

    /// The tasks that failed since the last call with nobody to read their
    /// output: a failure the app has to show, since no one else will.
    pub fn take_unread_failures(&self) -> Vec<TaskInfo> {
        lock(&self.0.unread_failures).drain(..).collect()
    }

    /// What the tasks of each kind that ended took, the kinds with the most
    /// busy time first.
    pub fn statistics(&self) -> Vec<KindStatistics> {
        lock(&self.0.statistics).by_kind()
    }

    /// Every live task and the last finished ones, by id.
    pub fn snapshot(&self) -> Vec<TaskInfo> {
        let now = self.0.now();
        // Snapshotting locks each record; not under the registry's lock, so
        // a worker finishing a task doesn't wait on the UI thread.
        let mut records: Vec<Arc<Record>> = lock(&self.0.live).values().cloned().collect();
        records.extend(lock(&self.0.finished).iter().cloned());
        let mut infos: Vec<TaskInfo> = records.iter().map(|record| record.snapshot(now)).collect();
        infos.sort_by_key(|info| info.id);
        // A task finishing between the two reads above is in both.
        infos.dedup_by_key(|info| info.id);
        infos
    }

    /// Every live task, by id: what a progress strip reads each frame, without
    /// the finished history.
    pub fn live_snapshot(&self) -> Vec<TaskInfo> {
        let now = self.0.now();
        let records: Vec<Arc<Record>> = lock(&self.0.live).values().cloned().collect();
        let mut infos: Vec<TaskInfo> = records.iter().map(|record| record.snapshot(now)).collect();
        infos.sort_by_key(|info| info.id);
        infos
    }

    /// Every live task's progress revision: what a reader compares to tell
    /// which tasks' progress changed since it last looked, before asking
    /// for their [`Self::info`].
    pub fn live_progress(&self) -> Vec<(TaskId, u64)> {
        lock(&self.0.live)
            .values()
            .map(|record| (record.id, record.progress.revision()))
            .collect()
    }

    pub fn info(&self, id: TaskId) -> Option<TaskInfo> {
        let record = lock(&self.0.live).get(&id).cloned().or_else(|| {
            lock(&self.0.finished)
                .iter()
                .find(|record| record.id == id)
                .cloned()
        });
        record.map(|record| record.snapshot(self.0.now()))
    }

    /// Entries queued on `lane`, ready or not.
    pub fn queued(&self, lane: Lane) -> usize {
        self.0.lanes.get(lane).len()
    }

    pub fn tasks_to_handle_before_quitting(&self) -> TasksToHandleBeforeQuitting {
        let mut plan = TasksToHandleBeforeQuitting::default();
        let mut live: Vec<Arc<Record>> = lock(&self.0.live).values().cloned().collect();
        live.sort_by_key(|record| record.id);
        for record in &live {
            match &record.policy.on_quit {
                OnQuit::Cancel => plan.cancel.push(record.id),
                OnQuit::Ask { what_is_lost } => plan.ask.push((record.id, what_is_lost.clone())),
                OnQuit::Finish => plan.finish.push(record.id),
            }
        }
        plan
    }

    /// Stops the workers, then cancels and drops every live task, whatever
    /// it was doing. A task still awaited by someone never answers after
    /// this; call it once nothing waits.
    pub fn shutdown(&self) {
        self.0.shutdown();
    }
}

impl Inner {
    pub(crate) fn now(&self) -> Instant {
        (self.clock)()
    }

    fn is_perform(&self) -> bool {
        self.perform.load(Ordering::Relaxed)
    }

    /// Runs `callback` on a live task, then wakes its lanes, since what the
    /// callback changed may make it, or a slice of it, runnable.
    fn with_live(&self, id: TaskId, callback: impl FnOnce(&Record)) {
        let record = lock(&self.live).get(&id).cloned();
        if let Some(record) = record {
            callback(&record);
            self.notify_lanes_of(&record);
        }
    }

    pub(crate) fn notify_lane(&self, lane: Lane) {
        self.lanes.get(lane).notify();
    }

    /// The task's lane and its slices'.
    fn notify_lanes_of(&self, record: &Record) {
        for lane in record.lanes() {
            self.notify_lane(lane);
        }
    }

    fn next_id(&self) -> TaskId {
        TaskId(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    fn finish(&self, record: &Arc<Record>, state: TaskState, error: Option<Error>) {
        self.finish_delivering(record, state, error, || {});
    }

    /// Ends a task, in this order: the registry forgets it, `deliver` lands
    /// its output, the record turns terminal. So the cancel an awaiter may
    /// issue the moment the output wakes it (dropping a `WhenUnwanted::Cancel`
    /// handle) finds no live task, and cannot cascade to children the task
    /// meant to leave running; and `is_finished` never says yes before
    /// `try_end` can answer. Once per record: a second call (a panic
    /// reaching `run_entry` after the first) is a no-op. See
    /// `192-Task System.md`.
    pub(super) fn finish_delivering(
        &self,
        record: &Arc<Record>,
        state: TaskState,
        error: Option<Error>,
        deliver: impl FnOnce(),
    ) {
        {
            // Moved from `live` to `finished` under the latter's lock, so a
            // reader that misses it in one finds it in the other.
            let mut finished = lock(&self.finished);
            if lock(&self.live).remove(&record.id).is_none() {
                return;
            }
            finished.push_back(record.clone());
            while finished.len() > FINISHED_KEPT {
                finished.pop_front();
            }
        }
        // Sampled before delivering: an awaiter the delivery wakes may read
        // the failure and drop its handle at once, and a handle dropped after
        // reading it must not make it unread.
        let awaited = record.is_awaited();
        deliver();
        let ended = record.finish(state, error, self.now());
        lock(&self.statistics).record(ended);
        // After the record turned terminal, so the frame it asks for finds
        // `try_end` answering.
        if let Some(hook) = self.wake_hook.get() {
            hook(Wake::TaskEnded);
        }
        if state == TaskState::Failed && !awaited {
            let mut unread = lock(&self.unread_failures);
            unread.push_back(record.snapshot(self.now()));
            while unread.len() > FINISHED_KEPT {
                unread.pop_front();
            }
        }
        if let Some(key) = &record.policy.key {
            // Keyed by output type too, which the record doesn't know; the
            // one entry pointing at this record is the one to drop.
            lock(&self.keyed)
                .retain(|(_, entry_key), entry| entry_key != key || entry.record.id != record.id);
        }
        // Over, the task wants nothing any more: every child nothing else
        // wants goes with it.
        self.withdraw_from_children(record);
        if let Some(hook) = self.event_hook.get() {
            hook(record.snapshot(self.now()));
        }
        // Last, so the hook sees the registry without the task: a trigger
        // re-arming from it spawns afresh instead of joining a keyed task on
        // its way out.
        if let Some(hook) = record.take_on_finish() {
            hook(record);
        }
    }

    /// Takes `interest` back from `record`, and cancels it if that was the
    /// last one. A `Dedup` joiner may be arriving right now: it looks the
    /// task up and becomes an interest under the keyed map's lock, so the
    /// interests are read again under that lock, and the key is withdrawn
    /// there before the cancel, so nobody joins a task on its way out.
    pub(crate) fn withdraw(&self, record: &Arc<Record>, interest: Interest) {
        if !record.withdraw_interest(interest) || record.is_finished() {
            return;
        }
        if self.withdraw_key_if(record, || !record.has_interest()) {
            self.cancel(record.id);
        }
    }

    /// The parent's interest, taken back from every child still live.
    fn withdraw_from_children(&self, parent: &Record) {
        for child in parent.children() {
            let child = lock(&self.live).get(&child).cloned();
            if let Some(child) = child {
                self.withdraw(&child, Interest::Parent);
            }
        }
    }

    pub(super) fn report_spawned(&self, record: &Record) {
        if let Some(hook) = self.event_hook.get() {
            hook(record.snapshot(self.now()));
        }
    }

    /// Moves a queued task's ready time and deadline, if it is still waiting
    /// for its first poll; see `LaneQueue::reschedule`.
    pub(crate) fn reschedule(&self, record: &Record, schedule: Schedule) -> Reschedule {
        self.lanes.get(record.lane()).reschedule(record, schedule)
    }

    /// Takes the task's key out of the map if `condition` still holds under
    /// the map's lock, the lock a spawn joins or supersedes under. `true`
    /// (always, for a task without a key) means the caller may go on and
    /// cancel: no spawn will find the task any more.
    pub(crate) fn withdraw_key_if(
        &self,
        record: &Record,
        condition: impl FnOnce() -> bool,
    ) -> bool {
        let Some(key) = &record.policy.key else {
            return true;
        };
        let mut keyed = lock(&self.keyed);
        if !condition() {
            return false;
        }
        keyed.retain(|(_, entry_key), entry| entry_key != key || entry.record.id != record.id);
        true
    }

    /// A force cancel: the task stops whatever wants it. Its children lose
    /// its interest, which cancels the ones nothing else wants.
    pub(crate) fn cancel(&self, id: TaskId) {
        let Some(record) = lock(&self.live).get(&id).cloned() else {
            return;
        };
        if record.is_finished() {
            return;
        }
        record.cancel();
        self.withdraw_from_children(&record);
        // A worker asleep on a lane has to see the cancelled entries: the
        // task's, and its slices'.
        self.notify_lanes_of(&record);
    }

    fn set_perform(&self, on: bool) {
        self.perform.store(on, Ordering::Relaxed);
        if on {
            // Started, not "running": a held task woken from an await sits
            // in a queue with whatever it allocated, which is what Perform
            // forbids keeping. Only entries that never ran are held
            // (`192-Task System.md`).
            let started: Vec<TaskId> = lock(&self.live)
                .values()
                .filter(|record| {
                    record.policy.in_perform == InPerform::Hold && record.has_started()
                })
                .map(|record| record.id)
                .collect();
            for id in started {
                self.cancel(id);
            }
        }
        self.lanes.notify_all();
    }
}

// The hand-polled tests' helpers, which the loom build (`loom_tests`) doesn't use.
#[cfg(all(test, not(loom)))]
impl Tasks {
    /// Pops the next runnable entry of `lane` without running it: what a
    /// worker does between its pop and its first poll of the entry, for a
    /// test to step into that window.
    pub(crate) fn pop_by_hand(&self, lane: Lane) -> Option<crate::queue::Entry> {
        self.0
            .lanes
            .get(lane)
            .pop_ready(self.0.now(), self.0.is_perform())
            .ok()
    }

    pub(crate) fn run_by_hand(&self, entry: crate::queue::Entry, resource: &mut dyn Any) {
        self.0.run_entry(entry, resource);
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Wakes the workers, which hold the lanes but only a `Weak` of this,
        // so they see it gone and return.
        self.lanes.notify_all();
    }
}
