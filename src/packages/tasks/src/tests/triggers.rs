use super::*;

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
fn a_trigger_whose_run_was_cancelled_can_run_again() {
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
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(logged(&log), ["save"]);
    tasks.cancel(trigger.task().unwrap());
    poll_all(&tasks, Lane::Cpu);
    assert!(!trigger.is_armed());
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
}

#[test]
fn a_trigger_whose_run_panicked_can_run_again() {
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
            save.body = body(|_| async { panic!("boom") });
            save
        },
    );
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert!(!trigger.is_armed());
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
}

fn reload_trigger(tasks: &Tasks, log: &Log, coalesce: Coalesce) -> Trigger<Probe> {
    let factory_log = log.clone();
    Trigger::new(tasks, coalesce, move || {
        probe("reload", Family::Background, &factory_log)
    })
}

const SLOW: Coalesce = Coalesce {
    settle: Duration::from_millis(100),
    min_interval: Duration::from_secs(5),
    max_delay: Duration::from_secs(30),
};

#[test]
fn force_runs_the_task_at_once_whatever_the_settings() {
    let (tasks, _, log) = tasks();
    let trigger = reload_trigger(&tasks, &log, SLOW);
    trigger.force().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
    // Forcing an already queued run moves it up too.
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
    trigger.force().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload", "reload"]);
}

#[test]
fn a_change_long_after_the_last_run_still_waits_to_settle() {
    let (tasks, clock, log) = tasks();
    let trigger = reload_trigger(&tasks, &log, SLOW);
    trigger.force().unwrap();
    poll_all(&tasks, Lane::Cpu);
    clock.advance(Duration::from_secs(60));
    trigger.arm().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
    clock.advance(Duration::from_millis(100));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload", "reload"]);
}

#[test]
fn a_trigger_dropped_while_its_task_is_queued_leaves_the_task_to_run() {
    let (tasks, _, log) = tasks();
    let trigger = reload_trigger(&tasks, &log, SLOW);
    trigger.force().unwrap();
    let id = trigger.task().unwrap();
    drop(trigger);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
    assert_eq!(tasks.info(id).unwrap().state, TaskState::Done);
}

#[test]
fn arming_a_trigger_whose_task_refuses_perform_mode_fails_while_in_it() {
    let (tasks, _, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(&tasks, SLOW, move || {
        let mut export = probe("export", Family::Requested, &factory_log);
        export.in_perform = InPerform::Refuse;
        export
    });
    tasks.set_perform(true);
    assert!(trigger.arm().is_err());
    assert!(!trigger.is_armed());
    tasks.set_perform(false);
    trigger.arm().unwrap();
    assert!(trigger.is_armed());
}

#[test]
fn a_trigger_whose_queued_task_was_cancelled_spawns_a_new_one_on_the_next_arm() {
    let (tasks, _, log) = tasks();
    let trigger = reload_trigger(&tasks, &log, SLOW);
    trigger.arm().unwrap();
    let first = trigger.task().unwrap();
    tasks.cancel(first);
    poll_all(&tasks, Lane::Cpu);
    assert!(logged(&log).is_empty());
    assert!(!trigger.is_armed());
    assert_eq!(trigger.task(), None);
    trigger.force().unwrap();
    assert_ne!(trigger.task(), Some(first));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
}

#[test]
fn a_trigger_names_its_task_while_queued_and_while_running() {
    let (tasks, _, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(&tasks, SLOW, move || {
        let mut save = probe("save", Family::Background, &factory_log);
        save.body = body(|task| async move {
            task.yield_now().await;
            Ok(1)
        });
        save
    });
    assert_eq!(trigger.task(), None);
    trigger.force().unwrap();
    let id = trigger.task().unwrap();
    assert_eq!(tasks.info(id).unwrap().state, TaskState::Queued);
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(trigger.task(), Some(id));
    assert!(trigger.is_armed());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(trigger.task(), None);
}

#[test]
fn a_trigger_is_rearmed_by_changes_during_its_run_only_once() {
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
    trigger.force().unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    // Three changes while it runs: one more run, not three.
    for _ in 0..3 {
        trigger.arm().unwrap();
    }
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
    assert!(!trigger.is_armed());
}

/// A triggered task that yields once, so a test can catch it mid-run.
fn yielding_trigger(tasks: &Tasks, log: &Log, coalesce: Coalesce) -> Trigger<Probe> {
    let factory_log = log.clone();
    Trigger::new(tasks, coalesce, move || {
        let mut save = probe("save", Family::Background, &factory_log);
        save.body = body(|task| async move {
            task.yield_now().await;
            Ok(1)
        });
        save
    })
}

const AT_ONCE: Coalesce = Coalesce {
    settle: Duration::ZERO,
    min_interval: Duration::ZERO,
    max_delay: Duration::from_secs(30),
};

#[test]
fn a_change_right_after_the_queued_run_was_cancelled_is_not_lost() {
    let (tasks, clock, log) = tasks();
    let trigger = reload_trigger(&tasks, &log, SLOW);
    trigger.arm().unwrap();
    tasks.cancel(trigger.task().unwrap());
    // Before any lane noticed the cancel: the queued task is still there,
    // but will only ever run to finish as cancelled.
    trigger.arm().unwrap();
    assert!(trigger.is_armed());
    poll_all(&tasks, Lane::Cpu);
    clock.advance(SLOW.settle);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload"]);
    assert!(!trigger.is_armed());
}

#[test]
fn changes_during_a_run_are_answered_when_they_settle_not_when_the_run_ends() {
    let (tasks, clock, log) = tasks();
    let trigger = yielding_trigger(
        &tasks,
        &log,
        Coalesce {
            settle: Duration::from_millis(100),
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(150),
        },
    );
    trigger.force().unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(logged(&log), ["save"]);
    // A change the run cannot see; it settles 100 ms from now, and must
    // have been answered 150 ms from now - counted from the change, not
    // from the end of the run it missed.
    trigger.arm().unwrap();
    clock.advance(Duration::from_millis(120));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
}

#[test]
fn a_force_during_a_run_makes_the_next_run_immediate() {
    let (tasks, _, log) = tasks();
    let trigger = yielding_trigger(&tasks, &log, SLOW);
    trigger.force().unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    trigger.force().unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
    assert!(!trigger.is_armed());
}

#[test]
fn a_rearm_of_a_dedup_keyed_task_spawns_the_next_run_instead_of_joining_the_last() {
    let (tasks, _, log) = tasks();
    let factory_log = log.clone();
    let trigger = Trigger::new(&tasks, AT_ONCE, move || {
        let mut save = probe("save", Family::Background, &factory_log);
        save.key = Some((TaskKey("save".to_owned()), KeyPolicy::Dedup));
        save.body = body(|task| async move {
            task.yield_now().await;
            Ok(1)
        });
        save
    });
    trigger.force().unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    trigger.arm().unwrap();
    // The re-arm happens as the first run finishes: it must find the key
    // free, not join the task on its way out and lose the run.
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["save", "save"]);
    assert!(!trigger.is_armed());
}

#[test]
fn a_change_landing_as_a_worker_pops_the_task_still_gets_a_run() {
    let (tasks, _, log) = tasks();
    let trigger = reload_trigger(&tasks, &log, AT_ONCE);
    trigger.force().unwrap();
    // The window between a worker's pop and its first poll: the entry is
    // out of the queue, the task has not run. A change now cannot reach
    // the run about to start, so it is owed one of its own.
    let entry = tasks.pop_by_hand(Lane::Cpu).unwrap();
    trigger.arm().unwrap();
    tasks.run_by_hand(entry, &mut ());
    assert_eq!(logged(&log), ["reload"]);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["reload", "reload"]);
    assert!(!trigger.is_armed());
}
