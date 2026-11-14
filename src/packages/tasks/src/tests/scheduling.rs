use super::*;
use utils::lock;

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

/// Three tasks whose run takes 10 ms of the test's clock each.
fn three_slow_tasks(tasks: &Tasks, clock: &Arc<TestClock>, log: &Log) {
    for name in ["first", "second", "third"] {
        let mut task = probe(name, Family::Visible, log);
        let clock = clock.clone();
        task.body = body(move |_| async move {
            clock.advance(Duration::from_millis(10));
            Ok(1)
        });
        tasks.spawn(task).unwrap();
    }
}

#[test]
fn budget_time_always_runs_one_entry_then_stops_once_spent() {
    let (tasks, clock, log) = tasks();
    let clock = Arc::new(clock);
    three_slow_tasks(&tasks, &clock, &log);
    // Spent by the first entry alone, which still runs.
    let outcome = tasks.poll(Lane::Cpu, &mut (), Budget::Time(Duration::from_millis(5)));
    assert_eq!((outcome.ran, outcome.remaining), (1, 2));
    // 10 ms in, under 25: a second one runs, which spends it.
    let outcome = tasks.poll(Lane::Cpu, &mut (), Budget::Time(Duration::from_millis(25)));
    assert_eq!((outcome.ran, outcome.remaining), (2, 0));
    assert_eq!(logged(&log), ["first", "second", "third"]);
}

#[test]
fn budget_count_runs_at_most_that_many() {
    let (tasks, clock, log) = tasks();
    three_slow_tasks(&tasks, &Arc::new(clock), &log);
    let outcome = tasks.poll(Lane::Cpu, &mut (), Budget::Count(2));
    assert_eq!((outcome.ran, outcome.remaining), (2, 1));
    let outcome = tasks.poll(Lane::Cpu, &mut (), Budget::Count(0));
    assert_eq!((outcome.ran, outcome.remaining), (0, 1));
}

#[test]
fn budget_all_runs_what_was_queued_when_the_poll_began_not_what_it_queued() {
    let (tasks, _, log) = tasks();
    let mut yielder = probe("yielder", Family::Visible, &log);
    yielder.body = body(|task| async move {
        loop {
            task.yield_now().await;
        }
    });
    let handle = tasks.spawn(yielder).unwrap();
    let outcome = tasks.poll(Lane::Cpu, &mut (), Budget::All);
    // Re-queued by its yield, and left for the next poll.
    assert_eq!((outcome.ran, outcome.remaining), (1, 1));
    assert_eq!(handle.state(), TaskState::Queued);
    let mut slicing = probe("slicing", Family::Visible, &log);
    slicing.body = body(|task| async move { task.cpu(|| 1).await });
    tasks.spawn(slicing).unwrap();
    let outcome = tasks.poll(Lane::Cpu, &mut (), Budget::All);
    // The yielder and `slicing` ran; the yielder's re-queue and the slice wait.
    assert_eq!((outcome.ran, outcome.remaining), (2, 2));
}

#[test]
fn a_yielding_task_lets_a_more_urgent_task_in_but_stays_ahead_of_its_equals() {
    let (tasks, _, log) = tasks();
    let mut yielder = probe("yielder", Family::Visible, &log);
    let resumed_log = log.clone();
    yielder.body = body(move |task| async move {
        task.yield_now().await;
        lock(&resumed_log).push("yielder resumed");
        Ok(1)
    });
    tasks.spawn(yielder).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    tasks
        .spawn(probe("awaited", Family::Awaited, &log))
        .unwrap();
    tasks
        .spawn(probe("visible", Family::Visible, &log))
        .unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(
        logged(&log),
        ["yielder", "awaited", "yielder resumed", "visible"]
    );
}

#[test]
fn a_lane_only_runs_its_own_entries() {
    let (tasks, _, log) = tasks();
    let mut blocking = probe("blocking", Family::Visible, &log);
    blocking.lane = Lane::Blocking;
    tasks.spawn(blocking).unwrap();
    tasks.spawn(probe("cpu", Family::Awaited, &log)).unwrap();
    poll_all(&tasks, Lane::Blocking);
    assert_eq!(logged(&log), ["blocking"]);
    assert_eq!(tasks.queued(Lane::Cpu), 1);
    poll_all(&tasks, Lane::Gpu);
    poll_all(&tasks, Lane::Main);
    assert_eq!(tasks.queued(Lane::Cpu), 1);
}

#[test]
fn a_main_lane_body_and_its_main_slice_receive_the_main_resource() {
    let (tasks, _, log) = tasks();
    let mut task = probe("main", Family::Visible, &log);
    task.lane = Lane::Main;
    task.body = body(|task| async move {
        task.main(|text: &mut String| text.push_str(" and slice"))
            .await?;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    let mut resource = "body".to_owned();
    for _ in 0..3 {
        tasks.poll(Lane::Main, &mut resource, Budget::All);
    }
    assert_eq!(resource, "body and slice");
    assert_eq!(handle.try_output().unwrap().unwrap(), 1);
}

#[test]
fn the_family_override_reorders_a_queued_task_and_shows_in_the_registry() {
    let (tasks, _, log) = tasks();
    let background = tasks
        .spawn(probe("background", Family::Background, &log))
        .unwrap();
    tasks
        .spawn(probe("visible", Family::Visible, &log))
        .unwrap();
    tasks.set_family_override(background.id(), Some(Family::Awaited));
    let info = tasks.info(background.id()).unwrap();
    assert_eq!(
        (info.family, info.effective_family),
        (Family::Awaited, Family::Awaited)
    );
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(logged(&log), ["background"]);
    let other = tasks
        .spawn(probe("other", Family::Background, &log))
        .unwrap();
    tasks.set_family_override(other.id(), Some(Family::Awaited));
    tasks.set_family_override(other.id(), None);
    assert_eq!(tasks.info(other.id()).unwrap().family, Family::Background);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["background", "visible", "other"]);
}

#[test]
fn a_cancelled_task_finishes_even_while_paused_or_held() {
    let (tasks, _, log) = tasks();
    let paused = tasks.spawn(probe("paused", Family::Visible, &log)).unwrap();
    tasks.pause(paused.id());
    let mut held = probe("held", Family::Visible, &log);
    held.in_perform = InPerform::Hold;
    let held = tasks.spawn(held).unwrap();
    tasks.set_perform(true);
    poll_all(&tasks, Lane::Cpu);
    assert!(logged(&log).is_empty());
    tasks.cancel(paused.id());
    tasks.cancel(held.id());
    poll_all(&tasks, Lane::Cpu);
    assert!(logged(&log).is_empty());
    assert!(is_cancelled(&paused.try_output().unwrap().unwrap_err()));
    assert!(is_cancelled(&held.try_output().unwrap().unwrap_err()));
    assert_eq!(tasks.queued(Lane::Cpu), 0);
}

#[test]
fn a_pause_holds_even_a_task_past_its_deadline() {
    let (tasks, clock, log) = tasks();
    let mut due = probe("due", Family::Awaited, &log);
    due.deadline = Some(Duration::ZERO);
    let due = tasks.spawn(due).unwrap();
    tasks.pause(due.id());
    clock.advance(Duration::from_secs(1));
    poll_all(&tasks, Lane::Cpu);
    assert!(logged(&log).is_empty());
    assert_eq!(tasks.info(due.id()).unwrap().state, TaskState::Queued);
}

#[test]
fn the_wake_hook_names_each_lane_that_gets_work() {
    let (tasks, _, log) = tasks();
    let woken: Arc<Mutex<Vec<Lane>>> = Arc::new(Mutex::new(Vec::new()));
    tasks.set_wake_hook({
        let woken = woken.clone();
        move |wake| match wake {
            Wake::LaneGotWork(lane) => lock(&woken).push(lane),
            Wake::TaskEnded => {}
        }
    });
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        task.gpu(|_: &mut ()| 1).await?;
        task.main(|_: &mut ()| 2).await
    });
    tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    poll_all(&tasks, Lane::Gpu);
    poll_all(&tasks, Lane::Cpu);
    poll_all(&tasks, Lane::Main);
    // The spawn, the Gpu slice, the re-queue after it, the Main slice, the
    // re-queue after that.
    assert_eq!(
        *lock(&woken),
        [Lane::Cpu, Lane::Gpu, Lane::Cpu, Lane::Main, Lane::Cpu]
    );
}

#[test]
fn the_wake_hook_is_told_each_time_a_task_ends() {
    let (tasks, _, log) = tasks();
    let ended = Arc::new(Mutex::new(0));
    tasks.set_wake_hook({
        let ended = ended.clone();
        move |wake| {
            if wake == Wake::TaskEnded {
                *lock(&ended) += 1;
            }
        }
    });
    let done = tasks.spawn(probe("done", Family::Visible, &log)).unwrap();
    let mut failing = probe("failing", Family::Visible, &log);
    failing.body = body(|_| async { Err(utils::user_error!("it failed")) });
    let failing = tasks.spawn(failing).unwrap();
    let cancelled = tasks
        .spawn(probe("cancelled", Family::Visible, &log))
        .unwrap();
    tasks.cancel(cancelled.id());
    poll_all(&tasks, Lane::Cpu);
    assert!(matches!(done.try_end(), Some(TaskEnd::Done(_))));
    assert!(matches!(failing.try_end(), Some(TaskEnd::Failed(_))));
    assert!(matches!(cancelled.try_end(), Some(TaskEnd::Cancelled)));
    assert_eq!(*lock(&ended), 3);
}

#[test]
fn entering_perform_cancels_a_held_task_that_yielded_rather_than_holding_it() {
    let (tasks, _, log) = tasks();
    let mut held = probe("held", Family::Visible, &log);
    held.in_perform = InPerform::Hold;
    held.body = body(|task| async move {
        task.yield_now().await;
        Ok(1)
    });
    let held = tasks.spawn(held).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    // Started, and queued again by its yield: in Perform, a started task is
    // cancelled, never kept with whatever it allocated.
    assert_eq!(held.state(), TaskState::Queued);
    tasks.set_perform(true);
    poll_all(&tasks, Lane::Cpu);
    assert!(is_cancelled(&held.try_output().unwrap().unwrap_err()));
    assert_eq!(tasks.queued(Lane::Cpu), 0);
}

#[test]
fn a_held_task_that_slipped_into_perform_runs_to_the_end_with_its_slices() {
    let (tasks, _, log) = tasks();
    let mut held = probe("held", Family::Visible, &log);
    held.in_perform = InPerform::Hold;
    held.body = body(|task| async move { task.cpu(|| 1).await });
    let held = tasks.spawn(held).unwrap();
    // Popped by a worker just before Perform was entered: it starts anyway,
    // and must then finish rather than wait on slices Perform holds.
    let entry = tasks.pop_by_hand(Lane::Cpu).unwrap();
    tasks.set_perform(true);
    tasks.run_by_hand(entry, &mut ());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(held.try_output().unwrap().unwrap(), 1);
}

#[test]
fn a_sleeping_task_holds_no_lane_and_wakes_on_time() {
    let (tasks, clock, log) = tasks();
    let mut sleeper = probe("sleeper", Family::Awaited, &log);
    sleeper.body = body(|task| async move {
        task.sleep(Duration::from_millis(100)).await;
        Ok(1)
    });
    let sleeper = tasks.spawn(sleeper).unwrap();
    tasks
        .spawn(probe("other", Family::Background, &log))
        .unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["sleeper", "other"]);
    assert_eq!(sleeper.state(), TaskState::Queued);
    clock.advance(Duration::from_millis(99));
    assert_eq!(poll_all(&tasks, Lane::Cpu).ran, 0);
    clock.advance(Duration::from_millis(1));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(sleeper.try_output().unwrap().unwrap(), 1);
}

/// A task woken during its poll can be picked up by a second worker before
/// the first one's poll has returned: the first worker's "it awaits
/// something" must not overwrite the second one's `Running`. Stepped by
/// hand, in the order two workers would interleave.
#[test]
fn a_poll_ending_after_the_next_one_began_leaves_the_task_running() {
    use crate::record::{Policy, Record, Schedule};
    let now = Instant::now();
    let record = Record::new(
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
    );
    let first = record.start_poll(now);
    // Woken during the first poll, queued, and popped by another worker.
    record.set_state_if_live(TaskState::Queued);
    let second = record.start_poll(now);
    record.poll_returned_pending(first);
    assert_eq!(record.state(), TaskState::Running);
    record.poll_returned_pending(second);
    assert_eq!(record.state(), TaskState::Waiting);
}
