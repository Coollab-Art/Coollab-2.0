//! A randomized model test: for many seeds, a script of random operations
//! (spawn with a random policy and body, cancel, pause, resume, drop a
//! handle, poll a lane, move the clock, toggle Perform, arm a trigger) drives
//! a `Tasks` with no workers, and the registry is checked against what the
//! model knows after every step. A failing seed replays exactly.

use super::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use utils::user_error;

const SEEDS: u64 = 300;
const STEPS: usize = 150;

#[test]
fn random_scripts_keep_every_invariant() {
    for seed in 1..=SEEDS {
        let mut model = Model::new(seed);
        for _ in 0..STEPS {
            model.step();
            model.check();
        }
        model.finish();
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.below(choices.len())]
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// What the model knows about a task it spawned, to predict the scheduler.
struct Known {
    holds: bool,
    deadline_at: Option<Instant>,
    when_unwanted: WhenUnwanted,
    key: Option<TaskKey>,
    /// Handles the model still holds, each an interest in the task.
    handles: usize,
    /// Made its own interest by a `detach`: no handle drop cancels it.
    detached: bool,
    /// Cancelled by the model, or superseded.
    cancelled: bool,
}

struct Model {
    seed: u64,
    rng: Rng,
    tasks: Tasks,
    clock: Arc<TestClock>,
    log: Log,
    handles: Vec<TaskHandle<u32>>,
    known: HashMap<TaskId, Known>,
    records: Vec<std::sync::Weak<crate::record::Record>>,
    trigger: Trigger<Probe>,
    trigger_tasks: HashSet<TaskId>,
    perform: bool,
    ops: Vec<String>,
}

impl Model {
    fn new(seed: u64) -> Self {
        let (tasks, clock, log) = tasks();
        let clock = Arc::new(clock);
        let factory_log = log.clone();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let trigger = Trigger::new(
            &tasks,
            Coalesce {
                settle: Duration::from_millis(rng.pick(&[0, 50, 100])),
                min_interval: Duration::from_millis(rng.pick(&[0, 200])),
                max_delay: Duration::from_millis(500),
            },
            move || {
                let mut task = probe("triggered", Family::Background, &factory_log);
                task.body = body(|task| async move {
                    task.yield_now().await;
                    Ok(1)
                });
                task
            },
        );
        Self {
            seed,
            rng,
            tasks,
            clock,
            log,
            handles: Vec::new(),
            known: HashMap::new(),
            records: Vec::new(),
            trigger,
            trigger_tasks: HashSet::new(),
            perform: false,
            ops: Vec::new(),
        }
    }

    fn step(&mut self) {
        match self.rng.below(100) {
            0..=29 => self.spawn(),
            30..=54 => self.poll(),
            55..=61 => self.cancel(),
            62..=66 => self.pause_or_resume(),
            67..=71 => self.override_family(),
            72..=79 => self.drop_or_detach_handle(),
            80..=87 => self
                .clock
                .advance(Duration::from_millis(self.rng.pick(&[1, 20, 100, 600]))),
            88..=91 => self.toggle_perform(),
            _ => self.arm_trigger(),
        }
    }

    fn spawn(&mut self) {
        let lane = self.rng.pick(&Lane::ALL);
        let family = self.rng.pick(&Family::ALL);
        let in_perform = self
            .rng
            .pick(&[InPerform::Continue, InPerform::Hold, InPerform::Refuse]);
        let when_unwanted = self
            .rng
            .pick(&[WhenUnwanted::Cancel, WhenUnwanted::Continue]);
        let deadline = self.rng.pick(&[
            None,
            None,
            Some(Duration::ZERO),
            Some(Duration::from_millis(50)),
        ]);
        let key = match self.rng.below(4) {
            0 => Some((
                TaskKey(format!("key{}", self.rng.below(3))),
                KeyPolicy::Supersede,
            )),
            1 => Some((
                TaskKey(format!("key{}", self.rng.below(3))),
                KeyPolicy::Dedup,
            )),
            _ => None,
        };
        let mut task = probe("task", family, &self.log);
        task.lane = lane;
        task.in_perform = in_perform;
        task.when_unwanted = when_unwanted;
        task.deadline = deadline;
        task.key = key.clone();
        task.body = random_body(&mut self.rng, &self.log, 0);
        let now = self.clock.now();
        let live_keyed = key.as_ref().and_then(|(key, _)| {
            self.known
                .iter()
                .find(|(id, known)| {
                    known.key.as_ref() == Some(key)
                        && !known.cancelled
                        && self
                            .tasks
                            .info(**id)
                            .is_some_and(|info| !info.state.is_terminal())
                })
                .map(|(id, _)| *id)
        });
        let Ok(handle) = self.tasks.spawn(task) else {
            self.ops.push(format!("spawn refused ({in_perform:?})"));
            assert!(
                self.perform && in_perform == InPerform::Refuse,
                "seed {}: a spawn was refused outside Perform mode",
                self.seed
            );
            return;
        };
        let id = handle.id();
        self.ops.push(format!("spawn {id} {lane:?} {family:?} {in_perform:?} {when_unwanted:?} {deadline:?} {key:?} live_keyed={live_keyed:?}"));
        if let (Some(live), Some((_, policy))) = (live_keyed, &key) {
            match policy {
                KeyPolicy::Dedup => {
                    assert_eq!(
                        id, live,
                        "seed {}: Dedup did not join the live task",
                        self.seed
                    );
                    self.known.get_mut(&live).unwrap().handles += 1;
                    self.handles.push(handle);
                    return;
                }
                KeyPolicy::Supersede => {
                    assert_ne!(id, live);
                    self.known.get_mut(&live).unwrap().cancelled = true;
                }
            }
        }
        self.records.push(Arc::downgrade(handle.record()));
        self.known.insert(
            id,
            Known {
                holds: in_perform == InPerform::Hold,
                deadline_at: deadline.map(|deadline| now + deadline),
                when_unwanted,
                key: key.map(|(key, _)| key),
                handles: 1,
                detached: false,
                cancelled: false,
            },
        );
        self.handles.push(handle);
    }

    fn poll(&mut self) {
        let lane = self.rng.pick(&Lane::ALL);
        let budget = self.rng.pick(&[
            Budget::Count(1),
            Budget::Count(3),
            Budget::All,
            Budget::Time(Duration::ZERO),
        ]);
        let before = self.tasks.snapshot();
        let polls_before: HashMap<TaskId, u64> = before
            .iter()
            .map(|info| (info.id, info.timing.polls))
            .collect();
        let predicted = self.predict_winner(lane);
        let candidates: Vec<String> = queued_entries(&before, lane)
            .map(|(info, slice)| {
                format!(
                    "{} slice={slice:?} parent={:?} family={:?}/{:?} paused={} deadline={:?} cancelled={:?}",
                    info.id,
                    info.parent,
                    info.family,
                    info.effective_family,
                    info.paused,
                    self.known.get(&info.id).map(|known| known
                        .deadline_at
                        .map(|at| at.saturating_duration_since(self.clock.now()))),
                    self.known.get(&info.id).map(|known| known.cancelled),
                )
            })
            .collect();
        self.ops.push(format!("poll {lane:?} {budget:?}"));
        let outcome = self.tasks.poll(lane, &mut (), budget);
        assert_eq!(
            outcome.remaining,
            self.tasks.queued(lane),
            "seed {}: `remaining` disagrees with `queued`",
            self.seed
        );
        if let Budget::Count(1) = budget
            && outcome.ran.len() == 1
        {
            let after = self.tasks.snapshot();
            // A task polled, or a slice gone from its task: one has run.
            let mut ran: Vec<EntryId> = after
                .iter()
                .filter(|info| {
                    polls_before
                        .get(&info.id)
                        .is_some_and(|polls| info.timing.polls > *polls)
                })
                .map(|info| (info.id, 0))
                .collect();
            let slices_after: HashSet<EntryId> = after
                .iter()
                .flat_map(|info| info.slices.iter().map(|slice| (info.id, slice.number)))
                .collect();
            ran.extend(
                before
                    .iter()
                    .flat_map(|info| info.slices.iter().map(|slice| (info.id, slice.number)))
                    .filter(|slice| !slices_after.contains(slice)),
            );
            if let Some(winner) = predicted
                && !ran.is_empty()
            {
                assert_eq!(
                    ran,
                    [winner],
                    "seed {}: the {lane:?} lane ran the wrong entry first (perform {}); candidates:
{}
ops:
{}",
                    self.seed,
                    self.perform,
                    candidates.join(
                        "
"
                    ),
                    self.ops.join(
                        "
"
                    )
                );
            }
        }
    }

    /// The entry the lane should pop next, or `None` when the model cannot
    /// tell: a candidate it may know as cancelled, or a trigger's task whose
    /// ready time it does not track.
    fn predict_winner(&self, lane: Lane) -> Option<EntryId> {
        let now = self.clock.now();
        let snapshot = self.tasks.snapshot();
        let by_id: HashMap<TaskId, &TaskInfo> =
            snapshot.iter().map(|info| (info.id, info)).collect();
        let mut best: Option<(Priority, EntryId)> = None;
        // A slice runs as its task says, so `info` is its task's.
        for (info, slice) in queued_entries(&snapshot, lane) {
            // The task this entry takes its policy from.
            let root = self.root_of(info, &by_id)?;
            if self.trigger_tasks.contains(&root) {
                return None;
            }
            let known = self.known.get(&root)?;
            // A slice of a task that is over may have lost its handle.
            if self.maybe_cancelled(info, &by_id) || (slice.is_some() && info.state.is_terminal()) {
                return None;
            }
            // Only a task that never ran is held.
            if info.paused || (self.perform && known.holds && info.timing.polls == 0) {
                continue;
            }
            // Due when any task above it is due; the model's children
            // declare no deadline of their own.
            let deadline_at = self.effective_deadline(info, &by_id);
            let due = deadline_at.is_some_and(|deadline_at| deadline_at <= now);
            let entry = (info.id, slice.unwrap_or(0));
            let priority = (
                due,
                Reverse(if due { deadline_at } else { None }),
                info.effective_family,
                Reverse(entry),
            );
            if best.is_none_or(|(best, _)| priority > best) {
                best = Some((priority, entry));
            }
        }
        best.map(|(_, entry)| entry)
    }

    fn effective_deadline(
        &self,
        info: &TaskInfo,
        by_id: &HashMap<TaskId, &TaskInfo>,
    ) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut current = Some(info);
        while let Some(info) = current {
            if let Some(deadline_at) = self.known.get(&info.id).and_then(|known| known.deadline_at)
            {
                earliest = Some(earliest.map_or(deadline_at, |earliest| earliest.min(deadline_at)));
            }
            current = info.parent.and_then(|parent| by_id.get(&parent).copied());
        }
        earliest
    }

    fn root_of(&self, info: &TaskInfo, by_id: &HashMap<TaskId, &TaskInfo>) -> Option<TaskId> {
        let mut current = info;
        while let Some(parent) = current.parent {
            current = by_id.get(&parent)?;
        }
        Some(current.id)
    }

    /// Whether the scheduler may see this entry as cancelled: the model
    /// cancelled it or a task above it, or a task above it ended otherwise
    /// than `Done` (which cancels what it started), or its parent is over
    /// and may have dropped its handle.
    fn maybe_cancelled(&self, info: &TaskInfo, by_id: &HashMap<TaskId, &TaskInfo>) -> bool {
        let mut current = Some(info);
        while let Some(info) = current {
            if self
                .known
                .get(&info.id)
                .is_some_and(|known| known.cancelled)
            {
                return true;
            }
            match info.parent {
                Some(parent) => match by_id.get(&parent) {
                    Some(parent) if !parent.state.is_terminal() => current = Some(parent),
                    _ => return true,
                },
                None => return false,
            }
        }
        false
    }

    fn cancel(&mut self) {
        if self.handles.is_empty() {
            return;
        }
        let index = self.rng.below(self.handles.len());
        let id = self.handles[index].id();
        self.ops.push(format!("cancel {id}"));
        if self.rng.chance(50) {
            self.handles[index].cancel();
        } else {
            self.tasks.cancel(id);
        }
        self.known.get_mut(&id).unwrap().cancelled = true;
    }

    fn pause_or_resume(&mut self) {
        let Some(id) = self.random_live_id() else {
            return;
        };
        self.ops.push(format!("pause/resume {id}"));
        if self.rng.chance(50) {
            self.tasks.pause(id);
        } else {
            self.tasks.resume(id);
        }
    }

    fn override_family(&mut self) {
        let Some(id) = self.random_live_id() else {
            return;
        };
        let family = if self.rng.chance(30) {
            None
        } else {
            Some(self.rng.pick(&Family::ALL))
        };
        self.tasks.set_family_override(id, family);
        if let Some(family) = family {
            let info = self.tasks.info(id).unwrap();
            assert_eq!(info.family, family);
            assert!(info.effective_family >= family);
        }
    }

    fn random_live_id(&mut self) -> Option<TaskId> {
        let live: Vec<TaskId> = self
            .tasks
            .snapshot()
            .into_iter()
            .filter(|info| !info.state.is_terminal())
            .map(|info| info.id)
            .collect();
        (!live.is_empty()).then(|| live[self.rng.below(live.len())])
    }

    fn drop_or_detach_handle(&mut self) {
        if self.handles.is_empty() {
            return;
        }
        let handle = self.handles.swap_remove(self.rng.below(self.handles.len()));
        let id = handle.id();
        let detach = self.rng.chance(30);
        self.ops.push(format!("drop {id} detach={detach}"));
        let known = self.known.get_mut(&id).unwrap();
        known.handles -= 1;
        if detach {
            handle.detach();
            known.detached = true;
        } else {
            drop(handle);
            // A top-level task's interests are its handles and itself.
            if known.handles == 0 && !known.detached && known.when_unwanted == WhenUnwanted::Cancel
            {
                known.cancelled = true;
            }
        }
    }

    fn toggle_perform(&mut self) {
        self.perform = !self.perform;
        self.ops.push(format!("perform {}", self.perform));
        if self.perform {
            // Entering Perform cancels the held tasks that already started -
            // a yielded one, queued again, included.
            for info in self.tasks.snapshot() {
                if info.timing.polls > 0
                    && let Some(known) = self.known.get_mut(&info.id)
                    && known.holds
                {
                    known.cancelled = true;
                }
            }
        }
        self.tasks.set_perform(self.perform);
        assert_eq!(self.tasks.is_perform(), self.perform);
    }

    fn arm_trigger(&mut self) {
        let result = if self.rng.chance(20) {
            self.trigger.force()
        } else {
            self.trigger.arm()
        };
        if result.is_ok()
            && let Some(id) = self.trigger.task()
        {
            self.trigger_tasks.insert(id);
        }
    }

    /// What must hold after every step.
    fn check(&self) {
        let snapshot = self.tasks.snapshot();
        for lane in Lane::ALL {
            let queued = queued_entries(&snapshot, lane).count();
            assert_eq!(
                self.tasks.queued(lane),
                queued,
                "seed {}: the {lane:?} lane and the registry disagree on what is queued",
                self.seed
            );
        }
        for info in &snapshot {
            assert_ne!(
                info.state,
                TaskState::Running,
                "seed {}: nothing runs between steps",
                self.seed
            );
            assert!(
                info.slices
                    .iter()
                    .all(|slice| slice.state == SliceState::Queued),
                "seed {}: a slice of {} runs between steps",
                self.seed,
                info.id
            );
            assert!(info.effective_family >= info.family);
        }
        for handle in &self.handles {
            let output = handle.try_output();
            assert_eq!(
                handle.is_finished(),
                output.is_some(),
                "seed {}: {handle:?} disagrees with its output",
                self.seed
            );
            match output {
                None => {}
                Some(Ok(_)) => assert_eq!(handle.state(), TaskState::Done),
                Some(Err(error)) if is_cancelled(&error) => {
                    assert_eq!(handle.state(), TaskState::Cancelled);
                }
                Some(Err(_)) => assert_eq!(handle.state(), TaskState::Failed),
            }
        }
    }

    /// Everything cancelled must finish once every lane is drained, and
    /// shutting down must free every record.
    fn finish(self) {
        self.tasks.set_perform(false);
        for _ in 0..20 {
            let ran: usize = Lane::ALL
                .iter()
                .map(|lane| poll_all(&self.tasks, *lane).ran.len())
                .sum();
            if ran == 0 {
                break;
            }
        }
        self.check();
        for (id, known) in &self.known {
            if known.cancelled {
                let state = self.tasks.info(*id).map(|info| info.state);
                assert!(
                    state.is_none_or(TaskState::is_terminal),
                    "seed {}: task {id} was cancelled but is {state:?} after draining",
                    self.seed
                );
            }
        }
        self.tasks.shutdown();
        for lane in Lane::ALL {
            assert_eq!(self.tasks.queued(lane), 0);
        }
        assert!(
            self.tasks
                .snapshot()
                .iter()
                .all(|info| info.state.is_terminal()),
            "seed {}: a task survived the shutdown",
            self.seed
        );
        let Model {
            handles,
            trigger,
            tasks,
            records,
            seed,
            ..
        } = self;
        drop(handles);
        drop(trigger);
        drop(tasks);
        for record in records {
            assert!(
                record.upgrade().is_none(),
                "seed {seed}: a record is still referenced after everything was dropped"
            );
        }
    }
}

/// A task's own entry is its slice 0.
type EntryId = (TaskId, u64);

type Priority = (bool, Reverse<Option<Instant>>, Family, Reverse<EntryId>);

/// What `lane` holds as the snapshot tells it: each queued task, and each
/// slice still listed on a task, with its number.
fn queued_entries(
    snapshot: &[TaskInfo],
    lane: Lane,
) -> impl Iterator<Item = (&TaskInfo, Option<u64>)> {
    snapshot.iter().flat_map(move |info| {
        let own = (info.lane == lane && info.state == TaskState::Queued).then_some((info, None));
        let slices = info
            .slices
            .iter()
            .filter(move |slice| slice.lane == lane)
            .map(move |slice| (info, Some(slice.number)));
        own.into_iter().chain(slices)
    })
}

/// A random body; `depth` bounds the nesting of child tasks.
fn random_body(rng: &mut Rng, log: &Log, depth: usize) -> Option<Body> {
    let choice = rng.below(if depth == 0 { 11 } else { 8 });
    match choice {
        0 => None,
        1 => body(|_| async { Err(user_error!("failed")) }),
        2 => body(|_| std::future::pending()),
        3 => {
            let yields = rng.below(3) + 1;
            body(move |task| async move {
                for _ in 0..yields {
                    task.yield_now().await;
                }
                Ok(1)
            })
        }
        4 => {
            let count = rng.below(3) + 1;
            body(move |task| async move {
                let slices: Vec<_> = (0..count)
                    .map(|index| task.cpu(move || index as u32))
                    .collect();
                let mut sum = 0;
                for slice in slices {
                    sum += slice.await?;
                }
                Ok(sum)
            })
        }
        5 => body(|task| async move {
            task.gpu(|_: &mut ()| 1).await?;
            task.main(|_: &mut ()| 2).await
        }),
        6 => body(|task| async move { task.blocking(|| -> u32 { panic!("slice boom") }).await }),
        7 => body(|task| async move {
            task.checkpoint()?;
            task.yield_now().await;
            task.checkpoint()?;
            Ok(1)
        }),
        8 => body(|_| async { panic!("task boom") }),
        _ => {
            let child_body = random_body(rng, log, depth + 1);
            let drop_handle = rng.chance(50);
            let child_policy = rng.pick(&[WhenUnwanted::Cancel, WhenUnwanted::Continue]);
            let log = log.clone();
            body(move |task| async move {
                let mut child = probe("child", Family::Visible, &log);
                child.when_unwanted = child_policy;
                child.body = child_body;
                let child = task.spawn(child)?;
                if drop_handle {
                    drop(child);
                    Ok(1)
                } else {
                    child.await
                }
            })
        }
    }
}
