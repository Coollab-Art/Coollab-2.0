//! Scheduling is exercised with no worker threads: every lane is polled by
//! hand, and time comes from a clock the test moves.

use crate::scheduler::Clock;
use crate::*;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use utils::Result;
use web_time::Instant;

type Log = Arc<Mutex<Vec<&'static str>>>;
type Body =
    Box<dyn FnOnce(TaskContext) -> Pin<Box<dyn Future<Output = Result<u32>> + Send>> + Send>;

/// A task whose policy is its fields. Logs its name when it starts, then
/// runs `body` if it has one.
struct Probe {
    name: &'static str,
    family: Family,
    lane: Lane,
    deadline: Option<Duration>,
    handle_drop: HandleDrop,
    in_perform: InPerform,
    key: Option<(TaskKey, KeyPolicy)>,
    log: Log,
    body: Option<Body>,
}

impl std::fmt::Debug for Probe {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Probe({})", self.name)
    }
}

impl Task for Probe {
    type Output = u32;

    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn family(&self) -> Family {
        self.family
    }

    fn lane(&self) -> Lane {
        self.lane
    }

    fn deadline(&self) -> Option<Duration> {
        self.deadline
    }

    fn on_handle_drop(&self) -> HandleDrop {
        self.handle_drop
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        self.in_perform
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        self.key.clone()
    }

    async fn run(self, task: TaskContext) -> Result<u32> {
        self.log.lock().unwrap().push(self.name);
        match self.body {
            Some(body) => body(task).await,
            None => Ok(1),
        }
    }
}

fn probe(name: &'static str, family: Family, log: &Log) -> Probe {
    Probe {
        name,
        family,
        lane: Lane::Cpu,
        deadline: None,
        handle_drop: HandleDrop::Detach,
        in_perform: InPerform::Continue,
        key: None,
        log: log.clone(),
        body: None,
    }
}

fn body<F: Future<Output = Result<u32>> + Send + 'static>(
    callback: impl FnOnce(TaskContext) -> F + Send + 'static,
) -> Option<Body> {
    Some(Box::new(move |task| Box::pin(callback(task))))
}

struct TestClock(Arc<Mutex<Instant>>);

impl TestClock {
    fn new() -> (Self, Clock) {
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock = now.clone();
        (Self(now), Arc::new(move || *clock.lock().unwrap()))
    }

    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

/// No workers: the test polls every lane itself.
fn tasks() -> (Tasks, TestClock, Log) {
    let (test_clock, clock) = TestClock::new();
    let tasks = Tasks::with_clock(
        Config {
            cpu_workers: 0,
            blocking_workers: 0,
        },
        clock,
    )
    .unwrap();
    (tasks, test_clock, Arc::new(Mutex::new(Vec::new())))
}

fn poll_all(tasks: &Tasks, lane: Lane) -> PollOutcome {
    tasks.poll(lane, &mut (), Budget::All)
}

fn logged(log: &Log) -> Vec<&'static str> {
    log.lock().unwrap().clone()
}

#[test]
fn families_run_in_order_of_importance() {
    let (tasks, _, log) = tasks();
    let _background = tasks.spawn(probe("background", Family::Background, &log));
    let _awaited = tasks.spawn(probe("awaited", Family::Awaited, &log));
    let _visible = tasks.spawn(probe("visible", Family::Visible, &log));
    let _requested = tasks.spawn(probe("requested", Family::Requested, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(
        logged(&log),
        ["awaited", "requested", "visible", "background"]
    );
}

#[test]
fn within_a_family_tasks_run_in_spawn_order() {
    let (tasks, _, log) = tasks();
    let _first = tasks.spawn(probe("first", Family::Visible, &log));
    let _second = tasks.spawn(probe("second", Family::Visible, &log));
    let _third = tasks.spawn(probe("third", Family::Visible, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["first", "second", "third"]);
}

#[test]
fn a_due_deadline_beats_every_family() {
    let (tasks, _, log) = tasks();
    let _awaited = tasks.spawn(probe("awaited", Family::Awaited, &log));
    let mut due = probe("due", Family::Background, &log);
    due.deadline = Some(Duration::ZERO);
    let _due = tasks.spawn(due);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["due", "awaited"]);
}

#[test]
fn among_due_tasks_the_earliest_deadline_runs_first() {
    let (tasks, clock, log) = tasks();
    let mut later = probe("later", Family::Background, &log);
    later.deadline = Some(Duration::from_secs(2));
    let mut sooner = probe("sooner", Family::Background, &log);
    sooner.deadline = Some(Duration::from_secs(1));
    let _later = tasks.spawn(later);
    let _sooner = tasks.spawn(sooner);
    clock.advance(Duration::from_secs(3));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["sooner", "later"]);
    let sooner = tasks
        .snapshot()
        .into_iter()
        .find(|info| info.name == "sooner")
        .unwrap();
    assert_eq!(sooner.timing.missed_deadline_by_ms, Some(2000));
}

#[test]
fn a_deadline_not_yet_due_does_not_promote() {
    let (tasks, _, log) = tasks();
    let mut deadline = probe("deadline", Family::Background, &log);
    deadline.deadline = Some(Duration::from_secs(10));
    let _deadline = tasks.spawn(deadline);
    let _visible = tasks.spawn(probe("visible", Family::Visible, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["visible", "deadline"]);
}

#[test]
fn supersede_cancels_the_task_with_the_same_key() {
    let (tasks, _, log) = tasks();
    let key = || Some((TaskKey("compile".to_owned()), KeyPolicy::Supersede));
    let mut first = probe("first", Family::Awaited, &log);
    first.key = key();
    let mut second = probe("second", Family::Awaited, &log);
    second.key = key();
    let first = tasks.spawn(first).unwrap();
    let second = tasks.spawn(second).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["second"]);
    assert!(is_cancelled(&first.try_output().unwrap().unwrap_err()));
    assert_eq!(second.try_output().unwrap().unwrap(), 1);
}

#[test]
fn dedup_returns_the_task_already_in_flight() {
    let (tasks, _, log) = tasks();
    let key = || Some((TaskKey("thumbnail/7".to_owned()), KeyPolicy::Dedup));
    let mut first = probe("first", Family::Visible, &log);
    first.key = key();
    let mut second = probe("second", Family::Visible, &log);
    second.key = key();
    let first = tasks.spawn(first).unwrap();
    let second = tasks.spawn(second).unwrap();
    assert_eq!(first.id(), second.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["first"]);
    assert_eq!(first.try_output().unwrap().unwrap(), 1);
    assert_eq!(second.try_output().unwrap().unwrap(), 1);
    // Once it is done, the key is free again.
    let mut third = probe("third", Family::Visible, &log);
    third.key = key();
    let third = tasks.spawn(third).unwrap();
    assert_ne!(third.id(), first.id());
}

#[test]
fn dropping_the_handle_cancels_or_detaches_as_the_task_declared() {
    let (tasks, _, log) = tasks();
    let mut cancelled = probe("cancelled", Family::Visible, &log);
    cancelled.handle_drop = HandleDrop::Cancel;
    drop(tasks.spawn(cancelled).unwrap());
    let mut detached = probe("detached", Family::Visible, &log);
    detached.handle_drop = HandleDrop::Detach;
    drop(tasks.spawn(detached).unwrap());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["detached"]);
    let states: Vec<TaskState> = tasks
        .snapshot()
        .into_iter()
        .map(|info| info.state)
        .collect();
    assert!(states.contains(&TaskState::Cancelled));
    assert!(states.contains(&TaskState::Done));
}

#[test]
fn a_paused_task_waits_until_resumed() {
    let (tasks, _, log) = tasks();
    let paused = tasks.spawn(probe("paused", Family::Awaited, &log)).unwrap();
    tasks.pause(paused.id());
    let _other = tasks.spawn(probe("other", Family::Background, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["other"]);
    tasks.resume(paused.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["other", "paused"]);
}

#[test]
fn slices_start_eagerly_and_their_results_are_awaited_later() {
    let (tasks, _, log) = tasks();
    let mut export = probe("export", Family::Requested, &log);
    let slice_log = log.clone();
    export.body = body(move |task| async move {
        let first = task.cpu({
            let log = slice_log.clone();
            move || {
                log.lock().unwrap().push("slice 1");
                10
            }
        });
        let second = task.cpu({
            let log = slice_log.clone();
            move || {
                log.lock().unwrap().push("slice 2");
                20
            }
        });
        Ok(first.await? + second.await?)
    });
    let export = tasks.spawn(export).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["export", "slice 1", "slice 2"]);
    assert_eq!(export.try_output().unwrap().unwrap(), 30);
}

#[test]
fn cancelling_a_task_skips_the_slices_it_had_started() {
    let (tasks, _, log) = tasks();
    let mut export = probe("export", Family::Requested, &log);
    let slice_log = log.clone();
    export.body = body(move |task| async move {
        let slice = task.cpu(move || {
            slice_log.lock().unwrap().push("slice");
            10
        });
        slice.await
    });
    let export = tasks.spawn(export).unwrap();
    // The parent runs and queues its slice; the slice has not run yet.
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(logged(&log), ["export"]);
    tasks.cancel(export.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["export"]);
    assert!(is_cancelled(&export.try_output().unwrap().unwrap_err()));
    assert!(
        tasks
            .snapshot()
            .iter()
            .filter(|info| info.kind == Kind::Slice)
            .all(|info| info.state == TaskState::Cancelled)
    );
}

#[test]
fn a_task_awaited_by_a_more_important_one_inherits_its_family() {
    let (tasks, _, log) = tasks();
    let background = tasks
        .spawn(probe("background", Family::Background, &log))
        .unwrap();
    let _visible = tasks.spawn(probe("visible", Family::Visible, &log));
    let mut awaited = probe("awaited", Family::Awaited, &log);
    awaited.body = body(move |_| background);
    let awaited = tasks.spawn(awaited).unwrap();
    poll_all(&tasks, Lane::Cpu);
    // `awaited` runs first and awaits `background`, which then outranks
    // `visible`.
    assert_eq!(logged(&log), ["awaited", "background", "visible"]);
    assert_eq!(awaited.try_output().unwrap().unwrap(), 1);
}

#[test]
fn perform_mode_refuses_holds_or_continues_as_the_task_declared() {
    let (tasks, _, log) = tasks();
    tasks.set_perform(true);
    let mut refused = probe("refused", Family::Requested, &log);
    refused.in_perform = InPerform::Refuse;
    assert!(tasks.spawn(refused).is_err());
    let mut held = probe("held", Family::Visible, &log);
    held.in_perform = InPerform::Hold;
    let _held = tasks.spawn(held).unwrap();
    let _continues = tasks.spawn(probe("continues", Family::Background, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["continues"]);
    tasks.set_perform(false);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["continues", "held"]);
}

#[test]
fn entering_perform_cancels_a_held_task_that_already_started() {
    let (tasks, _, log) = tasks();
    let mut held = probe("held", Family::Visible, &log);
    held.in_perform = InPerform::Hold;
    held.body = body(|_| async {
        std::future::pending::<()>().await;
        Ok(0)
    });
    let held = tasks.spawn(held).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(held.state(), TaskState::Waiting);
    tasks.set_perform(true);
    poll_all(&tasks, Lane::Cpu);
    assert!(is_cancelled(&held.try_output().unwrap().unwrap_err()));
}

#[test]
fn a_trigger_coalesces_changes_and_runs_once_they_settle() {
    let (tasks, clock, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(
        &tasks,
        Coalesce {
            settle: Duration::from_millis(100),
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(500),
        },
        move || probe("reload", Family::Background, &factory_log),
    );
    trigger.arm().unwrap();
    clock.advance(Duration::from_millis(50));
    trigger.arm().unwrap();
    assert_eq!(tasks.queued(Lane::Cpu), 1);
    // 120 ms after the first change, 70 after the last: not settled.
    clock.advance(Duration::from_millis(70));
    poll_all(&tasks, Lane::Cpu);
    assert!(logged(&log).is_empty());
    clock.advance(Duration::from_millis(40));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
    assert!(!trigger.is_armed());
}

#[test]
fn a_trigger_runs_by_its_max_delay_when_changes_never_stop() {
    let (tasks, clock, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(
        &tasks,
        Coalesce {
            settle: Duration::from_millis(100),
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(500),
        },
        move || probe("reload", Family::Background, &factory_log),
    );
    for _ in 0..9 {
        trigger.arm().unwrap();
        clock.advance(Duration::from_millis(50));
        poll_all(&tasks, Lane::Cpu);
        assert!(logged(&log).is_empty());
    }
    // 500 ms after the first change: due, and ahead of everything else.
    trigger.arm().unwrap();
    clock.advance(Duration::from_millis(50));
    let _awaited = tasks.spawn(probe("awaited", Family::Awaited, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload", "awaited"]);
}

#[test]
fn a_trigger_spaces_runs_by_its_min_interval() {
    let (tasks, clock, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(
        &tasks,
        Coalesce {
            settle: Duration::ZERO,
            min_interval: Duration::from_secs(5),
            max_delay: Duration::from_secs(30),
        },
        move || probe("save", Family::Background, &factory_log),
    );
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save"]);
    clock.advance(Duration::from_secs(1));
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save"]);
    clock.advance(Duration::from_secs(4));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
}

#[test]
fn a_trigger_armed_while_its_task_runs_arms_another_run() {
    let (tasks, _, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(
        &tasks,
        Coalesce {
            settle: Duration::ZERO,
            min_interval: Duration::ZERO,
            max_delay: Duration::from_secs(30),
        },
        move || {
            let mut save = probe("save", Family::Background, &factory_log);
            save.body = body(|task| async move {
                task.yield_now().await;
                Ok(1)
            });
            save
        },
    );
    trigger.arm().unwrap();
    // Runs until its yield, then is armed again while still running.
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(logged(&log), ["save"]);
    trigger.arm().unwrap();
    assert!(trigger.is_armed());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
}

#[test]
fn the_registry_follows_a_task_from_queued_to_done() {
    let (tasks, _, log) = tasks();
    let handle = tasks.spawn(probe("task", Family::Visible, &log)).unwrap();
    assert_eq!(tasks.info(handle.id()).unwrap().state, TaskState::Queued);
    poll_all(&tasks, Lane::Cpu);
    let info = tasks.info(handle.id()).unwrap();
    assert_eq!(info.state, TaskState::Done);
    assert_eq!(info.timing.polls, 1);
    assert!(info.details.contains("task"));
}

#[test]
fn a_task_that_panics_fails_with_an_internal_error() {
    let (tasks, _, log) = tasks();
    let mut panicking = probe("panicking", Family::Visible, &log);
    panicking.body = body(|_| async { panic!("boom") });
    let handle = tasks.spawn(panicking).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let error = handle.try_output().unwrap().unwrap_err();
    assert!(utils::is_internal(&error));
    assert_eq!(tasks.info(handle.id()).unwrap().state, TaskState::Failed);
    // The scheduler survived it.
    let _next = tasks.spawn(probe("next", Family::Visible, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["panicking", "next"]);
}

#[test]
fn a_slice_asking_for_the_wrong_resource_fails_internally() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.gpu(|_: &mut String| 1).await });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    tasks.poll(Lane::Gpu, &mut 0u32, Budget::All);
    poll_all(&tasks, Lane::Cpu);
    assert!(utils::is_internal(
        &handle.try_output().unwrap().unwrap_err()
    ));
}

#[test]
fn a_gpu_slice_receives_the_resource_the_lane_is_polled_with() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        task.gpu(|counter: &mut u32| {
            *counter += 1;
            *counter
        })
        .await
    });
    let handle = tasks.spawn(task).unwrap();
    let mut counter = 41u32;
    poll_all(&tasks, Lane::Cpu);
    tasks.poll(Lane::Gpu, &mut counter, Budget::All);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.try_output().unwrap().unwrap(), 42);
    assert_eq!(counter, 42);
}

#[test]
fn the_quit_plan_sorts_live_tasks_by_their_policy() {
    let (tasks, _, log) = tasks();
    struct Export;
    impl std::fmt::Debug for Export {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "Export")
        }
    }
    impl Task for Export {
        type Output = u32;
        fn name(&self) -> String {
            "export".to_owned()
        }
        fn family(&self) -> Family {
            Family::Requested
        }
        fn lane(&self) -> Lane {
            Lane::Cpu
        }
        fn deadline(&self) -> Option<Duration> {
            None
        }
        fn on_handle_drop(&self) -> HandleDrop {
            HandleDrop::Detach
        }
        fn visibility(&self) -> Visibility {
            Visibility::ProgressBar
        }
        fn in_perform(&self) -> InPerform {
            InPerform::Refuse
        }
        fn on_app_quit(&self) -> OnQuit {
            OnQuit::Ask {
                what_is_lost: "the export".to_owned(),
            }
        }
        fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
            None
        }
        async fn run(self, _: TaskContext) -> Result<u32> {
            Ok(1)
        }
    }
    let export = tasks.spawn(Export).unwrap();
    let cancelled = tasks
        .spawn(probe("thumbnail", Family::Background, &log))
        .unwrap();
    let plan = tasks.quit_plan();
    assert_eq!(plan.ask, [(export.id(), "the export".to_owned())]);
    assert_eq!(plan.cancel, [cancelled.id()]);
    assert!(plan.finish.is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn block_on_awaits_a_task_run_by_a_worker() {
    let tasks = Tasks::new(Config {
        cpu_workers: 1,
        blocking_workers: 0,
    })
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut task = probe("worker", Family::Visible, &log);
    task.body = body(|_| async { Ok(42) });
    let handle = tasks.spawn(task).unwrap();
    assert_eq!(block_on(handle).unwrap(), 42);
    tasks.shutdown();
}
