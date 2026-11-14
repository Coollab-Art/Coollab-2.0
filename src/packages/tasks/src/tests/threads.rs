//! The only tests that start worker threads: the handshakes between a
//! worker and another thread, which hand polling cannot reach.

use super::*;
use utils::lock;

/// Fails loudly instead of hanging: a stuck task is what these races produce.
/// Spins rather than sleeps, so what the caller does next lands as close to
/// the worker's own next step as possible.
fn wait_until_finished<T: Clone>(handle: &TaskHandle<T>) {
    let started = Instant::now();
    while !handle.is_finished() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{handle:?} never finished"
        );
        std::hint::spin_loop();
    }
}

/// A short busy wait of varying length, to sweep an action across the
/// worker's timeline instead of always landing at the same point of it.
fn jitter(seed: &mut u64) {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    for _ in 0..(*seed % 2000) {
        std::hint::spin_loop();
    }
}

/// Runs `iteration` on several threads for two seconds, each with its own
/// jitter seed.
fn stress(tasks: &Tasks, iteration: impl Fn(&Tasks, &mut u64) + Sync) {
    std::thread::scope(|scope| {
        for thread in 0..4u64 {
            let tasks = tasks.clone();
            let iteration = &iteration;
            scope.spawn(move || {
                let mut seed = 0x9E37_79B9_7F4A_7C15 ^ (thread + 1);
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(2) {
                    iteration(&tasks, &mut seed);
                }
            });
        }
    });
}

#[test]
fn block_on_awaits_a_task_run_by_a_worker() {
    let tasks = Tasks::new(Config {
        cpu_workers: 1,
        blocking_workers: 0,
        worker_stack_size: None,
    })
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut task = probe("worker", Family::Visible, &log);
    task.body = body(|_| async { Ok(42) });
    let handle = tasks.spawn(task).unwrap();
    assert_eq!(block_on(handle).unwrap(), 42);
    tasks.shutdown();
}

/// Its output is not `Clone`, which awaiting a handle would need, and a
/// slice it starts runs on the same workers.
#[test]
fn run_and_wait_returns_what_the_work_returns() {
    let tasks = Tasks::new(Config {
        cpu_workers: 1,
        blocking_workers: 0,
        worker_stack_size: None,
    })
    .unwrap();
    struct NotClone(u32);
    let output = tasks
        .run_and_wait("work", |task| async move {
            let half = task.cpu(|| 21).await?;
            Ok(NotClone(half * 2))
        })
        .unwrap();
    assert_eq!(output.0, 42);
    let failed = tasks.run_and_wait("failing", |_| async {
        Err::<(), _>(utils::user_error!("it fails"))
    });
    assert!(failed.is_err());
    tasks.shutdown();
}

/// Recurses deeper than the 8 MB `RUST_MIN_STACK` gives cargo's threads
/// (`src/.cargo/config.toml`), which a worker without a stack size of its
/// own would get too: a worker ignoring its configured size overflows.
#[test]
fn a_worker_has_the_stack_size_it_is_configured_with() {
    const KIBIBYTES_DEEP: u64 = 16 * 1024;
    fn recurse(depth: u64) -> u32 {
        let frame = std::hint::black_box([0u8; 1024]);
        if depth == 0 {
            u32::from(frame[0])
        } else {
            recurse(depth - 1) + u32::from(frame[1])
        }
    }

    let tasks = Tasks::new(Config {
        cpu_workers: 1,
        blocking_workers: 0,
        worker_stack_size: Some(64 * 1024 * 1024),
    })
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut task = probe("deep", Family::Visible, &log);
    task.body = body(|_| async { Ok(recurse(KIBIBYTES_DEEP)) });
    let handle = tasks.spawn(task).unwrap();
    assert_eq!(block_on(handle).unwrap(), 0);
    tasks.shutdown();
}

/// The lost-wakeup guard, stepped through by hand: what a worker does
/// between an empty scan and its sleep, with a push landing in between.
/// Fails by timeout rather than hanging. Not a stress test, since other
/// spawns would mask the loss: any later push re-wakes the worker.
#[test]
fn a_lane_wait_returns_at_once_if_the_queue_changed_since_it_looked() {
    use crate::queue::{Entry, LaneQueue};
    use crate::record::{Policy, Record, Schedule};
    let queue = Arc::new(LaneQueue::default());
    let now = Instant::now();
    let Err(idle) = queue.pop_ready(now, false) else {
        panic!("an empty lane has nothing to pop");
    };
    let record = Arc::new(Record::new(
        TaskId(1),
        "task".to_owned(),
        String::new(),
        None,
        Policy {
            family: Family::Visible,
            lane: Lane::Cpu,
            when_unwanted: WhenUnwanted::Continue,
            visibility: Visibility::Invisible,
            in_perform: InPerform::Continue,
            on_quit: OnQuit::Cancel,
            user_cancel: UserCancel::Allowed,
            key: None,
            kind: "Test",
        },
        Schedule {
            ready_at: now,
            deadline_at: None,
        },
        now,
    ));
    queue.push(Entry::Slice {
        slice: record.add_slice(Lane::Cpu, now),
        task: record,
        work: Box::new(|_| {}),
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("sleeping worker".into())
        .spawn({
            let queue = queue.clone();
            move || {
                queue.wait(idle, now);
                let _ = sender.send(());
            }
        })
        .unwrap();
    assert!(
        receiver.recv_timeout(Duration::from_secs(5)).is_ok(),
        "the worker slept through the push"
    );
}

/// Real threads, on purpose: this race lives between a cancel on one thread
/// and a poll on a worker, which no hand-polled test reaches. A correct
/// scheduler always passes; a broken one leaves a task `Waiting` within
/// the iterations here every time it was tried.
#[test]
fn stress_a_cancel_always_reaches_a_task_being_polled() {
    let tasks = Tasks::new(Config {
        cpu_workers: 1,
        blocking_workers: 0,
        worker_stack_size: None,
    })
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    stress(&tasks, |tasks, seed| {
        // Awaits forever, so only the cancel can finish it; the cancel is
        // sent while the worker is giving it its first poll.
        let mut task = probe("forever", Family::Visible, &log);
        task.body = body(|_| async {
            std::future::pending::<()>().await;
            Ok(0)
        });
        let handle = tasks.spawn(task).unwrap();
        jitter(seed);
        handle.cancel();
        wait_until_finished(&handle);
    });
    tasks.shutdown();
}

// The battery below is `#[ignore]`d: each test hammers the scheduler with
// real threads for seconds. CI runs them with `cargo test -p tasks --
// --ignored`; locally, run one when touching what it exercises. Every one
// fails by timeout, never by hanging, and ends by checking that nothing
// leaked.

fn stress_tasks(cpu_workers: usize) -> Tasks {
    Tasks::new(Config {
        cpu_workers,
        blocking_workers: 1,
        worker_stack_size: None,
    })
    .unwrap()
}

/// Shuts down and checks the registry is empty of live tasks and that every
/// record the test saw has been freed.
fn finish_stress(tasks: Tasks, records: Vec<std::sync::Weak<crate::record::Record>>) {
    tasks.shutdown();
    assert!(
        tasks.snapshot().iter().all(|info| info.state.is_terminal()),
        "a task survived the shutdown"
    );
    drop(tasks);
    assert!(
        records.iter().all(|record| record.upgrade().is_none()),
        "a record leaked"
    );
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_supersede_storm_leaves_exactly_one_winner_per_round() {
    let tasks = stress_tasks(2);
    let log = Arc::new(Mutex::new(Vec::new()));
    let records = Mutex::new(Vec::new());
    {
        let (tasks, log, records) = (&tasks, &log, &records);
        std::thread::scope(|scope| {
            for thread in 0..4u64 {
                scope.spawn(move || {
                    let mut seed = 0xD1B5_4A32_D192_ED03 ^ (thread + 1);
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_secs(2) {
                        let mut task = probe("compile", Family::Awaited, log);
                        task.key = Some((TaskKey("compile".to_owned()), KeyPolicy::Supersede));
                        task.body = body(|task| async move {
                            task.yield_now().await;
                            Ok(1)
                        });
                        let handle = tasks.spawn(task).unwrap();
                        lock(records).push(Arc::downgrade(handle.record()));
                        jitter(&mut seed);
                        wait_until_finished(&handle);
                        // Superseded, or done: never anything else.
                        match handle.try_output().unwrap() {
                            Ok(value) => assert_eq!(value, 1),
                            Err(error) => assert!(is_cancelled(&error)),
                        }
                    }
                });
            }
        });
    }
    // Once every spawner stops, the last one standing finishes as `Done`.
    let mut last = probe("compile", Family::Awaited, &log);
    last.key = Some((TaskKey("compile".to_owned()), KeyPolicy::Supersede));
    let last = tasks.spawn(last).unwrap();
    wait_until_finished(&last);
    assert_eq!(last.try_output().unwrap().unwrap(), 1);
    finish_stress(tasks, records.into_inner().unwrap());
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_dedup_storm_shares_one_task_per_key_at_a_time() {
    let tasks = stress_tasks(2);
    let log = Arc::new(Mutex::new(Vec::new()));
    let records = Mutex::new(Vec::new());
    {
        let (tasks, log, records) = (&tasks, &log, &records);
        std::thread::scope(|scope| {
            for thread in 0..4u64 {
                scope.spawn(move || {
                    let mut seed = 0x8F1B_BCDC_BFA5_3E0B ^ (thread + 1);
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_secs(2) {
                        let key = TaskKey(format!("thumbnail/{}", seed % 3));
                        let mut task = probe("thumbnail", Family::Visible, log);
                        task.when_unwanted = WhenUnwanted::Cancel;
                        task.key = Some((key, KeyPolicy::Dedup));
                        task.body = body(|task| async move {
                            task.cpu(|| 1).await?;
                            task.yield_now().await;
                            Ok(1)
                        });
                        let handle = tasks.spawn(task).unwrap();
                        lock(records).push(Arc::downgrade(handle.record()));
                        jitter(&mut seed);
                        // Every joiner gets the one output; a handle dropped
                        // early must not cancel the task under the others.
                        if seed % 4 == 0 {
                            drop(handle);
                        } else {
                            wait_until_finished(&handle);
                            assert_eq!(handle.try_output().unwrap().unwrap(), 1);
                        }
                    }
                });
            }
        });
    }
    finish_stress(tasks, records.into_inner().unwrap());
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_handle_drop_storm_leaves_nothing_waiting() {
    let tasks = stress_tasks(2);
    let log = Arc::new(Mutex::new(Vec::new()));
    let records = Mutex::new(Vec::new());
    {
        let (tasks, log, records) = (&tasks, &log, &records);
        std::thread::scope(|scope| {
            for thread in 0..4u64 {
                scope.spawn(move || {
                    let mut seed = 0x2545_F491_4F6C_DD1D ^ (thread + 1);
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_secs(2) {
                        let mut task = probe("answer", Family::Awaited, log);
                        task.when_unwanted = WhenUnwanted::Cancel;
                        task.body = body(|task| async move {
                            task.blocking(std::thread::yield_now).await?;
                            std::future::pending::<()>().await;
                            Ok(0)
                        });
                        let handle = tasks.spawn(task).unwrap();
                        let record = handle.record().clone();
                        lock(records).push(Arc::downgrade(&record));
                        jitter(&mut seed);
                        drop(handle);
                        let dropped_at = Instant::now();
                        while !record.is_finished() {
                            assert!(
                                dropped_at.elapsed() < Duration::from_secs(10),
                                "{} never finished after its handle was dropped",
                                record.id
                            );
                            std::hint::spin_loop();
                        }
                    }
                });
            }
        });
    }
    finish_stress(tasks, records.into_inner().unwrap());
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_one_worker_running_bodies_that_await_their_own_slices_never_deadlocks() {
    let tasks = stress_tasks(1);
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut records = Vec::new();
    let handles: Vec<_> = (0..200)
        .map(|index| {
            let mut task = probe("pipeline", Family::ALL[index % 4], &log);
            task.body = body(move |task| async move {
                let slices: Vec<_> = (0..4).map(|_| task.cpu(|| 1u32)).collect();
                let mut sum = 0;
                for slice in slices {
                    sum += slice.await?;
                }
                let nested = task.spawn({
                    let mut child =
                        probe("child", Family::Visible, &Arc::new(Mutex::new(Vec::new())));
                    child.body = body(|task| async move { task.cpu(|| 2).await });
                    child
                })?;
                Ok(sum + nested.await?)
            });
            tasks.spawn(task).unwrap()
        })
        .collect();
    for handle in &handles {
        records.push(Arc::downgrade(handle.record()));
        wait_until_finished(handle);
        assert_eq!(handle.try_output().unwrap().unwrap(), 6);
    }
    drop(handles);
    finish_stress(tasks, records);
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_shutdown_while_saturated_joins_and_answers_or_cancels_everything() {
    for round in 0..20u64 {
        let tasks = stress_tasks(3);
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut records = Vec::new();
        let mut seed = 0x1234_5678_9ABC_DEF1 ^ (round + 1);
        let handles: Vec<_> = (0..300)
            .map(|index| {
                let mut task = probe("work", Family::ALL[index % 4], &log);
                task.body = match index % 3 {
                    0 => body(|task| async move {
                        for _ in 0..50 {
                            task.cpu(|| 1).await?;
                        }
                        Ok(1)
                    }),
                    1 => body(|_| std::future::pending()),
                    _ => body(|task| async move {
                        loop {
                            task.yield_now().await;
                            task.checkpoint()?;
                        }
                    }),
                };
                tasks.spawn(task).unwrap()
            })
            .collect();
        for handle in &handles {
            records.push(Arc::downgrade(handle.record()));
        }
        jitter(&mut seed);
        let started = Instant::now();
        tasks.shutdown();
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "shutdown took too long"
        );
        for lane in Lane::ALL {
            assert_eq!(tasks.queued(lane), 0);
        }
        for handle in &handles {
            assert!(handle.is_finished(), "{handle:?} outlived the shutdown");
        }
        drop(handles);
        drop(tasks);
        assert!(records.iter().all(|record| record.upgrade().is_none()));
    }
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_perform_toggled_during_a_storm_never_runs_a_held_task_in_perform() {
    let tasks = stress_tasks(2);
    let log = Arc::new(Mutex::new(Vec::new()));
    let records = Mutex::new(Vec::new());
    // What every held body checks when it runs: Perform must be off, or the
    // task was cancelled on the way in.
    let violations = Arc::new(AtomicUsizeCounter::default());
    let stop = AtomicBoolFlag::default();
    {
        let (tasks, log, records, violations, stop) = (&tasks, &log, &records, &violations, &stop);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut seed = 0x0BAD_5EED_0BAD_5EED;
                while !stop.is_set() {
                    jitter(&mut seed);
                    tasks.set_perform(!tasks.is_perform());
                }
                tasks.set_perform(false);
            });
            for thread in 0..3u64 {
                scope.spawn(move || {
                    let mut seed = 0x7F4A_7C15_9E37_79B9 ^ (thread + 1);
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_secs(2) {
                        let mut task = probe("held", Family::Visible, log);
                        task.in_perform = InPerform::Hold;
                        let tasks_for_body = tasks.clone();
                        let violations = violations.clone();
                        task.body = body(move |task| async move {
                            if tasks_for_body.is_perform() && !task.is_cancelled() {
                                violations.bump();
                            }
                            task.yield_now().await;
                            Ok(1)
                        });
                        let handle = tasks.spawn(task).unwrap();
                        lock(records).push(Arc::downgrade(handle.record()));
                        jitter(&mut seed);
                        if seed % 2 == 0 {
                            tasks.set_perform(false);
                        }
                        // Released from Perform eventually, or cancelled by it.
                        wait_until_finished(&handle);
                    }
                });
            }
            stop.set();
        });
    }
    // The check in the body and the toggle race by a hair: a body that
    // started just before Perform was entered legitimately sees it on. The
    // scheduler never *starts* one in Perform, which is what the count
    // staying tiny shows; an off-by-design failure would be hundreds.
    assert!(
        violations.get() < 20,
        "{} held tasks ran in Perform",
        violations.get()
    );
    finish_stress(tasks, records.into_inner().unwrap());
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_deadline_tasks_under_saturation_all_run_and_record_their_lateness() {
    let tasks = stress_tasks(1);
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut records = Vec::new();
    // A wall of background work, then a few deadline tasks that must get
    // through it.
    let wall: Vec<_> = (0..200)
        .map(|_| {
            let mut task = probe("wall", Family::Background, &log);
            task.body = body(|task| async move {
                task.cpu(|| std::thread::sleep(Duration::from_millis(1)))
                    .await?;
                Ok(1)
            });
            tasks.spawn(task).unwrap()
        })
        .collect();
    let urgent: Vec<_> = (0..10)
        .map(|_| {
            let mut task = probe("urgent", Family::Background, &log);
            task.deadline = Some(Duration::from_millis(5));
            tasks.spawn(task).unwrap()
        })
        .collect();
    for handle in &urgent {
        records.push(Arc::downgrade(handle.record()));
        wait_until_finished(handle);
        let info = tasks.info(handle.id()).unwrap();
        assert_eq!(info.state, TaskState::Done);
        assert!(info.timing.waited_for_lane_ms.is_some());
    }
    // Every urgent task ran before the wall was half through.
    let wall_done = wall.iter().filter(|handle| handle.is_finished()).count();
    assert!(
        wall_done < 100,
        "{wall_done} wall tasks ran before the deadlines"
    );
    for handle in &wall {
        records.push(Arc::downgrade(handle.record()));
        wait_until_finished(handle);
    }
    drop((wall, urgent));
    finish_stress(tasks, records);
}

#[test]
#[ignore = "stress: seconds of real threads"]
fn stress_a_trigger_armed_from_many_threads_runs_and_settles() {
    let tasks = stress_tasks(1);
    let log = Arc::new(Mutex::new(Vec::new()));
    let runs = Arc::new(AtomicUsizeCounter::default());
    let trigger = Trigger::new(
        &tasks,
        Coalesce {
            settle: Duration::from_millis(5),
            min_interval: Duration::from_millis(10),
            max_delay: Duration::from_millis(50),
        },
        {
            let runs = runs.clone();
            let log = log.clone();
            move || {
                let mut save = probe("save", Family::Background, &log);
                let runs = runs.clone();
                save.body = body(move |_| async move {
                    runs.bump();
                    Ok(1)
                });
                save
            }
        },
    );
    let trigger = &trigger;
    std::thread::scope(|scope| {
        for thread in 0..4u64 {
            scope.spawn(move || {
                let mut seed = 0x5851_F42D_4C95_7F2D ^ (thread + 1);
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(2) {
                    trigger.arm().unwrap();
                    jitter(&mut seed);
                }
            });
        }
    });
    // Rate-limited: two seconds at 10 ms apart is at most ~200 runs.
    assert!(runs.get() > 0 && runs.get() <= 250, "{} runs", runs.get());
    let settled_at = Instant::now();
    while trigger.is_armed() {
        assert!(
            settled_at.elapsed() < Duration::from_secs(10),
            "the trigger never settled"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    finish_stress(tasks, Vec::new());
}

/// A counter and a flag for the stress tests' own bookkeeping.
#[derive(Default)]
struct AtomicUsizeCounter(std::sync::atomic::AtomicUsize);

impl AtomicUsizeCounter {
    fn bump(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn get(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Default)]
struct AtomicBoolFlag(std::sync::atomic::AtomicBool);

impl AtomicBoolFlag {
    fn set(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn is_set(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// A worker waiting for a sleep to end, on a clock driven by hand, runs it
/// as soon as the clock is moved past it - not when its wait, measured on
/// the clock as it was, runs out.
#[test]
fn moving_the_clock_wakes_a_worker_waiting_on_a_sleep() {
    let (test_clock, clock) = TestClock::new();
    let tasks = Tasks::with_clock(
        Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        },
        clock,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut task = probe("sleeper", Family::Visible, &log);
    task.body = body(|task| async move {
        task.sleep(Duration::from_secs(3600)).await;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(!handle.is_finished());

    test_clock.advance(Duration::from_secs(3600));
    tasks.clock_moved();
    wait_until_finished(&handle);
}
