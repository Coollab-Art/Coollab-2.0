use super::*;
use utils::lock;
use utils::user_error;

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
    assert_eq!(error.kind(), utils::ErrorKind::Internal);
    assert_eq!(tasks.info(handle.id()).unwrap().state, TaskState::Failed);
    // The scheduler survived it.
    let _next = tasks.spawn(probe("next", Family::Visible, &log));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["panicking", "next"]);
}

#[test]
fn the_tasks_to_handle_before_quitting_sorts_live_tasks_by_their_policy() {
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

        fn kind(&self) -> &'static str {
            utils::short_type_name::<Self>()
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
        fn when_unwanted(&self) -> WhenUnwanted {
            WhenUnwanted::Continue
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

        fn user_cancel(&self) -> UserCancel {
            UserCancel::Allowed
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
    let plan = tasks.tasks_to_handle_before_quitting();
    assert_eq!(plan.ask, [(export.id(), "the export".to_owned())]);
    assert_eq!(plan.cancel, [cancelled.id()]);
    assert!(plan.finish.is_empty());
}

#[test]
fn a_finished_task_reports_the_timing_of_its_last_poll() {
    let (tasks, clock, log) = tasks();
    let clock = Arc::new(clock);
    let mut task = probe("task", Family::Visible, &log);
    let advance = clock.clone();
    // A one-poll task, like a compile: all of its work is in the poll that
    // also finishes it.
    task.body = body(move |_| async move {
        advance.advance(Duration::from_millis(50));
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let timing = tasks.info(handle.id()).unwrap().timing;
    assert_eq!(timing.busy_ms, 50);
    assert_eq!(timing.longest_poll_ms, 50);
}

#[test]
fn a_finished_task_is_freed_once_nothing_refers_to_it() {
    let (tasks, _, log) = tasks();
    let handle = tasks.spawn(probe("task", Family::Visible, &log)).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let record = Arc::downgrade(handle.record());
    drop(handle);
    // Pushed out of the monitor's history.
    for _ in 0..crate::scheduler::FINISHED_KEPT {
        tasks.spawn(probe("filler", Family::Visible, &log)).unwrap();
        poll_all(&tasks, Lane::Cpu);
    }
    // Its waker would keep `async-task`'s allocation alive, whose metadata
    // is the record itself: a leak per finished task.
    assert!(record.upgrade().is_none());
}

#[test]
fn spawning_after_shutdown_is_refused() {
    let (tasks, _, log) = tasks();
    tasks.shutdown();
    assert!(tasks.spawn(probe("late", Family::Visible, &log)).is_err());
}

#[test]
fn the_history_keeps_the_last_finished_tasks_only() {
    let (tasks, _, log) = tasks();
    let first = tasks.spawn(probe("first", Family::Visible, &log)).unwrap();
    for _ in 0..crate::scheduler::FINISHED_KEPT {
        tasks.spawn(probe("filler", Family::Visible, &log)).unwrap();
    }
    poll_all(&tasks, Lane::Cpu);
    let snapshot = tasks.snapshot();
    assert_eq!(snapshot.len(), crate::scheduler::FINISHED_KEPT);
    assert!(snapshot.iter().all(|info| info.id != first.id()));
    assert!(tasks.info(first.id()).is_none());
    // The handle still has the output: the history is for the monitor only.
    assert_eq!(first.try_output().unwrap().unwrap(), 1);
}

#[test]
fn slices_are_not_tasks_of_the_registry() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        task.cpu(|| 1).await?;
        task.cpu(|| 2).await
    });
    let first = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let second = tasks.spawn(probe("second", Family::Visible, &log)).unwrap();
    assert_eq!(tasks.snapshot().len(), 2);
    // Its slices took no task id.
    assert_eq!(second.id().0, first.id().0 + 1);
}

#[test]
fn an_unknown_id_has_no_info() {
    let (tasks, _, _) = tasks();
    assert!(tasks.info(TaskId(42)).is_none());
}

#[test]
fn the_snapshot_is_sorted_by_id_across_live_and_finished_tasks() {
    let (tasks, _, log) = tasks();
    let mut pending = probe("pending", Family::Awaited, &log);
    pending.body = body(|_| std::future::pending());
    let a = tasks.spawn(pending).unwrap();
    let b = tasks.spawn(probe("b", Family::Visible, &log)).unwrap();
    let c = tasks.spawn(probe("c", Family::Background, &log)).unwrap();
    tasks.pause(c.id());
    poll_all(&tasks, Lane::Cpu);
    let ids: Vec<TaskId> = tasks.snapshot().into_iter().map(|info| info.id).collect();
    assert_eq!(ids, [a.id(), b.id(), c.id()]);
}

#[test]
fn a_failed_task_records_its_error() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|_| async { Err(user_error!("the disk is full")) });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let info = tasks.info(handle.id()).unwrap();
    assert_eq!(info.state, TaskState::Failed);
    assert!(info.error.unwrap().to_string().contains("disk"));
    let error = handle.try_output().unwrap().unwrap_err();
    assert_ne!(error.kind(), utils::ErrorKind::Internal);
    assert!(!is_cancelled(&error));
}

#[test]
fn timing_counts_the_wait_for_a_lane_and_freezes_the_age_at_the_finish() {
    let (tasks, clock, log) = tasks();
    let handle = tasks.spawn(probe("task", Family::Visible, &log)).unwrap();
    clock.advance(Duration::from_millis(30));
    assert_eq!(tasks.info(handle.id()).unwrap().timing.age_ms, 30);
    poll_all(&tasks, Lane::Cpu);
    clock.advance(Duration::from_millis(100));
    let timing = tasks.info(handle.id()).unwrap().timing;
    assert_eq!(timing.waited_for_lane_ms, Some(30));
    assert_eq!(timing.age_ms, 30);
    assert_eq!(timing.missed_deadline_by_ms, None);
}

#[test]
fn timing_counts_every_poll() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        task.yield_now().await;
        task.yield_now().await;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(handle.id()).unwrap().timing.polls, 3);
}

#[test]
fn progress_is_indeterminate_without_a_total_and_clamps_at_one() {
    let progress = Progress::default();
    assert_eq!(progress.fraction(), None);
    progress.advance(3);
    assert_eq!(progress.total(), None);
    progress.set_total(4);
    assert_eq!(progress.fraction(), Some(0.75));
    progress.advance(5);
    assert_eq!(progress.fraction(), Some(1.0));
    progress.set_status("encoding");
    let snapshot = progress.snapshot();
    assert_eq!((snapshot.done, snapshot.total), (8, Some(4)));
    assert_eq!(snapshot.status, "encoding");
}

#[test]
fn shutdown_cancels_what_was_queued_and_empties_the_lanes() {
    let (tasks, _, log) = tasks();
    let mut waiting = probe("waiting", Family::Visible, &log);
    // On the lane cleared last: dropping its slice wakes the task, which
    // lands on the Cpu lane after that one was cleared.
    waiting.body = body(|task| async move { task.blocking(|| 1).await });
    let waiting = tasks.spawn(waiting).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let queued = tasks.spawn(probe("queued", Family::Visible, &log)).unwrap();
    tasks.shutdown();
    for lane in Lane::ALL {
        assert_eq!(tasks.queued(lane), 0);
    }
    assert_eq!(queued.state(), TaskState::Cancelled);
    assert_eq!(waiting.state(), TaskState::Cancelled);
    // Cancelled by dropping, not by running: no output ever comes, which is
    // why a shutdown waits for nothing to be awaited any more.
    assert!(waiting.try_output().is_none());
    assert!(queued.try_output().is_none());
    assert!(tasks.spawn(probe("late", Family::Visible, &log)).is_err());
}

#[test]
fn the_tasks_to_handle_before_quitting_ignores_slices_and_finished_tasks() {
    let (tasks, _, log) = tasks();
    let done = tasks.spawn(probe("done", Family::Visible, &log)).unwrap();
    let mut slicing = probe("slicing", Family::Visible, &log);
    slicing.body = body(|task| async move { task.gpu(|_: &mut ()| 1).await });
    let slicing = tasks.spawn(slicing).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(done.state(), TaskState::Done);
    assert_eq!(tasks.queued(Lane::Gpu), 1);
    assert_eq!(
        tasks.tasks_to_handle_before_quitting().cancel,
        [slicing.id()]
    );
}

#[test]
fn snapshots_name_the_task_and_what_it_declared() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Requested, &log);
    task.lane = Lane::Blocking;
    task.in_perform = InPerform::Hold;
    task.key = Some((TaskKey("k".to_owned()), KeyPolicy::Supersede));
    let handle = tasks.spawn(task).unwrap();
    let info = tasks.info(handle.id()).unwrap();
    assert_eq!(info.name, "task");
    assert!(info.details.contains("task"));
    assert_eq!(info.lane, Lane::Blocking);
    assert_eq!(info.family, Family::Requested);
    assert_eq!(info.in_perform, InPerform::Hold);
    assert_eq!(info.key, Some(TaskKey("k".to_owned())));
    assert_eq!(info.parent, None);
    assert!(!info.paused);
}

#[test]
fn a_task_woken_after_the_registry_is_gone_is_freed() {
    let (tasks, _, log) = tasks();
    let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|_| async move {
        let _ = receiver.await;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.state(), TaskState::Waiting);
    let record = Arc::downgrade(handle.record());
    drop(handle);
    drop(tasks);
    // The wake finds no registry to queue the task on, so the task drops
    // there; its record must not keep its own waker, or the two keep each
    // other alive.
    let _ = sender.send(());
    assert!(record.upgrade().is_none());
}

/// A periodic task sleeps queued: the registry says until when, so a
/// monitor can tell it from one waiting for a free lane.
#[test]
fn a_sleeping_task_reports_when_it_may_run_again() {
    let (tasks, clock, log) = tasks();
    let mut sleeper = probe("sleeper", Family::Background, &log);
    sleeper.body = body(|task| async move {
        task.sleep(Duration::from_secs(5)).await;
        Ok(1)
    });
    let sleeper = tasks.spawn(sleeper).unwrap();
    assert_eq!(tasks.info(sleeper.id()).unwrap().ready_in_ms, None);

    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(tasks.info(sleeper.id()).unwrap().ready_in_ms, Some(5000));

    clock.advance(Duration::from_secs(2));
    assert_eq!(tasks.info(sleeper.id()).unwrap().ready_in_ms, Some(3000));
}

#[test]
fn a_failure_nobody_reads_is_kept_for_the_app_and_one_read_is_not() {
    let (tasks, _, log) = tasks();
    let failing = |name| {
        let mut task = probe(name, Family::Visible, &log);
        task.body = body(|_| async { Err(utils::user_error!("it broke")) });
        task
    };
    // `WhenUnwanted::Continue`: dropping the handle leaves it running, and
    // nobody is left to read how it ends.
    drop(tasks.spawn(failing("unread")).unwrap());
    let read = tasks.spawn(failing("read")).unwrap();
    poll_all(&tasks, Lane::Cpu);

    let unread: Vec<String> = tasks
        .take_unread_failures()
        .into_iter()
        .map(|info| info.name)
        .collect();
    assert_eq!(unread, ["unread"]);
    assert!(tasks.take_unread_failures().is_empty());
    assert!(matches!(read.try_end(), Some(TaskEnd::Failed(_))));
}

/// An awaiter woken by the failure may read it and drop its handle before
/// the scheduler is done finishing the task: it still read it.
#[test]
fn a_failure_whose_awaiter_drops_its_handle_on_wake_is_read() {
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Wake, Waker};

    struct DropOnWake(Mutex<Option<TaskHandle<u32>>>);
    impl Wake for DropOnWake {
        fn wake(self: Arc<Self>) {
            lock(&self.0).take();
        }
    }

    let (tasks, _, log) = tasks();
    let mut failing = probe("failing", Family::Visible, &log);
    failing.body = body(|_| async { Err(user_error!("it broke")) });
    let awaiter = Arc::new(DropOnWake(Mutex::new(Some(tasks.spawn(failing).unwrap()))));
    let waker = Waker::from(awaiter.clone());
    {
        let mut handle = lock(&awaiter.0);
        let handle = handle.as_mut().unwrap();
        assert!(
            std::pin::Pin::new(handle)
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
    }
    poll_all(&tasks, Lane::Cpu);
    assert!(lock(&awaiter.0).is_none(), "woken");
    assert!(tasks.take_unread_failures().is_empty());
}

/// What a live task's numbers can't say once it is gone: how long its kind
/// usually waits for a lane, and takes from spawn to end.
#[test]
fn an_ended_task_lands_in_the_statistics_of_its_kind() {
    let (tasks, clock, log) = tasks();
    let _handle = tasks.spawn(probe("waits", Family::Visible, &log)).unwrap();
    clock.advance(Duration::from_millis(30));
    poll_all(&tasks, Lane::Cpu);
    let probes = probe_statistics(&tasks);
    assert_eq!((probes.count, probes.cancelled), (1, 0));
    let waited = probes.waited_for_lane.unwrap();
    assert!(waited.median_in_milliseconds >= 29.0, "{probes:?}");
    assert!(
        probes.spawn_to_end.unwrap().median_in_milliseconds >= 29.0,
        "{probes:?}"
    );
}

/// A cancelled task is counted, but its half-run would drag down the
/// durations of a kind cancelled often: they are of the tasks done.
#[test]
fn a_cancelled_task_is_counted_but_not_timed() {
    let (tasks, _, log) = tasks();
    let handle = tasks
        .spawn(probe("cancelled", Family::Visible, &log))
        .unwrap();
    tasks.cancel(handle.id());
    poll_all(&tasks, Lane::Cpu);
    let probes = probe_statistics(&tasks);
    assert_eq!((probes.count, probes.cancelled), (1, 1));
    assert!(
        probes.spawn_to_end.is_none() && probes.busy.is_none(),
        "{probes:?}"
    );
}

#[test]
fn a_failed_task_is_counted_as_failed() {
    let (tasks, _, log) = tasks();
    let mut failing = probe("failing", Family::Visible, &log);
    failing.body = body(|_| async { Err(user_error!("no")) });
    let _handle = tasks.spawn(failing).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let probes = probe_statistics(&tasks);
    assert_eq!((probes.count, probes.failed), (1, 1));
}

fn probe_statistics(tasks: &Tasks) -> KindStatistics {
    let statistics = tasks.statistics();
    statistics
        .iter()
        .find(|of_kind| of_kind.kind == "Probe")
        .unwrap_or_else(|| panic!("no Probe in {statistics:?}"))
        .clone()
}
