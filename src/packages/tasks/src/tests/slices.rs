use super::*;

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
    assert!(tasks.info(export.id()).unwrap().slices.is_empty());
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
    assert_eq!(
        handle.try_output().unwrap().unwrap_err().kind(),
        utils::ErrorKind::Internal
    );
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
fn dropping_a_slice_handle_before_it_runs_skips_the_slice() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    let slice_log = log.clone();
    task.body = body(move |task| async move {
        drop(task.cpu(move || slice_log.lock().unwrap().push("slice")));
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task"]);
    assert_eq!(handle.try_output().unwrap().unwrap(), 1);
}

#[test]
fn pausing_a_task_holds_the_slices_it_had_started() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    let slice_log = log.clone();
    task.body = body(move |task| async move {
        task.cpu(move || slice_log.lock().unwrap().push("slice"))
            .await?;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    tasks.pause(handle.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task"]);
    assert_eq!(tasks.queued(Lane::Cpu), 1);
    tasks.resume(handle.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task", "slice"]);
    assert_eq!(handle.try_output().unwrap().unwrap(), 1);
}

#[test]
fn a_task_lists_its_slices_until_they_ran() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        let first = task.cpu(|| 1);
        let second = task.gpu(|_: &mut ()| 2);
        Ok(first.await? + second.await?)
    });
    let handle = tasks.spawn(task).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    let slices = tasks.info(handle.id()).unwrap().slices;
    assert_eq!(
        slices.iter().map(|slice| slice.lane).collect::<Vec<_>>(),
        [Lane::Cpu, Lane::Gpu]
    );
    assert!(slices.iter().all(|slice| slice.state == SliceState::Queued));
    poll_all(&tasks, Lane::Cpu);
    tasks.poll(Lane::Gpu, &mut (), Budget::All);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.try_output().unwrap().unwrap(), 3);
    assert!(tasks.info(handle.id()).unwrap().slices.is_empty());
}

#[test]
fn a_slice_of_an_older_task_runs_before_a_newer_task_of_its_family() {
    let (tasks, _, log) = tasks();
    let mut older = probe("older", Family::Visible, &log);
    let slice_log = log.clone();
    older.body = body(move |task| async move {
        task.cpu(move || slice_log.lock().unwrap().push("older slice"))
            .await?;
        Ok(1)
    });
    tasks.spawn(older).unwrap();
    let newer = tasks.spawn(probe("newer", Family::Visible, &log)).unwrap();
    // Runs `older`, which queues its slice behind `newer`.
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["older", "older slice", "newer"]);
    assert_eq!(newer.try_output().unwrap().unwrap(), 1);
}

#[test]
fn a_slice_started_by_a_cancelled_task_is_skipped() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    let slice_log = log.clone();
    let canceller = tasks.clone();
    task.body = body(move |task| async move {
        // Cancelled after the cascade to its children ran, so a slice it
        // starts now has to see it on its own.
        canceller.cancel(task.id());
        task.cpu(move || slice_log.lock().unwrap().push("slice"))
            .await?;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task"]);
    assert!(is_cancelled(&handle.try_output().unwrap().unwrap_err()));
}

#[test]
fn a_slice_that_panics_fails_its_task_with_an_internal_error() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        task.cpu(|| -> u32 { panic!("boom") }).await?;
        Ok(1)
    });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let error = handle.try_output().unwrap().unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::Internal);
    assert_eq!(tasks.info(handle.id()).unwrap().state, TaskState::Failed);
    // The lane survived it.
    tasks.spawn(probe("next", Family::Visible, &log)).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task", "next"]);
}

#[test]
fn a_slice_runs_as_its_parents_deadline_says() {
    let (tasks, clock, log) = tasks();
    let mut due = probe("due", Family::Background, &log);
    due.deadline = Some(Duration::from_millis(10));
    let slice_log = log.clone();
    due.body = body(move |task| async move {
        task.cpu(move || slice_log.lock().unwrap().push("due slice"))
            .await?;
        Ok(1)
    });
    tasks.spawn(due).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    let mut awaited = probe("awaited", Family::Awaited, &log);
    awaited.body = body(|task| async move { task.cpu(|| 1).await });
    tasks.spawn(awaited).unwrap();
    // Past the parent's deadline: its slice outranks the awaited task.
    clock.advance(Duration::from_millis(20));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["due", "due slice", "awaited"]);
}

#[test]
fn a_slice_is_lifted_with_its_parent_after_it_was_queued() {
    let (tasks, _, log) = tasks();
    let mut background = probe("background", Family::Background, &log);
    let slice_log = log.clone();
    background.body = body(move |task| async move {
        task.cpu(move || slice_log.lock().unwrap().push("background slice"))
            .await?;
        Ok(1)
    });
    let background = tasks.spawn(background).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    tasks
        .spawn(probe("requested", Family::Requested, &log))
        .unwrap();
    let mut awaited = probe("awaited", Family::Awaited, &log);
    awaited.body = body(move |_| background);
    tasks.spawn(awaited).unwrap();
    poll_all(&tasks, Lane::Cpu);
    // Awaiting `background` lifts it to Awaited, and its queued slice with it.
    assert_eq!(
        logged(&log),
        ["background", "awaited", "background slice", "requested"]
    );
}

#[test]
fn a_slice_on_a_lane_nobody_polls_keeps_its_task_waiting() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.gpu(|_: &mut ()| 1).await });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.state(), TaskState::Waiting);
    assert_eq!(tasks.queued(Lane::Gpu), 1);
    assert!(handle.try_output().is_none());
}

#[test]
fn a_blocking_slice_runs_on_the_blocking_lane() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.blocking(|| 7).await });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.queued(Lane::Blocking), 1);
    poll_all(&tasks, Lane::Blocking);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.try_output().unwrap().unwrap(), 7);
}

#[test]
fn slices_run_in_the_order_they_were_started() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    let slice_log = log.clone();
    task.body = body(move |task| async move {
        let slices: Vec<_> = ["a", "b", "c"]
            .into_iter()
            .map(|name| {
                let log = slice_log.clone();
                task.cpu(move || log.lock().unwrap().push(name))
            })
            .collect();
        for slice in slices {
            slice.await?;
        }
        Ok(1)
    });
    tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task", "a", "b", "c"]);
}

#[test]
fn a_finished_slice_wakes_its_task_which_finishes_on_its_next_poll() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.cpu(|| 1).await });
    let handle = tasks.spawn(task).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(handle.state(), TaskState::Waiting);
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(handle.state(), TaskState::Queued);
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    assert_eq!(handle.state(), TaskState::Done);
    assert_eq!(tasks.info(handle.id()).unwrap().timing.polls, 2);
}

#[test]
fn a_cancelled_slice_is_not_promoted_above_live_work() {
    // Cancelled entries sort first so they finish promptly, which is only
    // right because a cancelled slice does no work.
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Background, &log);
    let slice_log = log.clone();
    task.body = body(move |task| async move {
        let slice = task.cpu(move || slice_log.lock().unwrap().push("slice"));
        drop(slice);
        std::future::pending::<()>().await;
        Ok(1)
    });
    tasks.spawn(task).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    tasks
        .spawn(probe("visible", Family::Visible, &log))
        .unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task", "visible"]);
    assert_eq!(tasks.queued(Lane::Cpu), 0);
}

#[test]
fn a_lanes_scope_wraps_each_slice_and_its_error_fails_the_slice() {
    let (tasks, _, log) = tasks();
    let scope_log = log.clone();
    tasks.set_slice_scope(Lane::Gpu, move |counter: &mut u32, slice| {
        scope_log.lock().unwrap().push("enter");
        slice(counter);
        scope_log.lock().unwrap().push("exit");
        if *counter > 1 {
            return Err(utils::user_error!("the scope caught something"));
        }
        Ok(())
    });
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        let first = task
            .gpu(|counter: &mut u32| {
                *counter += 1;
                *counter
            })
            .await?;
        let second = task
            .gpu(|counter: &mut u32| {
                *counter += 1;
                *counter
            })
            .await;
        assert!(second.is_err());
        Ok(first)
    });
    let handle = tasks.spawn(task).unwrap();
    let mut counter = 0u32;
    for _ in 0..3 {
        poll_all(&tasks, Lane::Cpu);
        tasks.poll(Lane::Gpu, &mut counter, Budget::All);
    }
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.try_output().unwrap().unwrap(), 1);
    assert_eq!(logged(&log), ["task", "enter", "exit", "enter", "exit"]);
}

#[test]
fn a_scope_that_skips_its_slice_fails_it_internally() {
    let (tasks, _, log) = tasks();
    tasks.set_slice_scope(Lane::Gpu, |_: &mut (), _| Ok(()));
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.gpu(|_: &mut ()| 1).await });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    tasks.poll(Lane::Gpu, &mut (), Budget::All);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(
        handle.try_output().unwrap().unwrap_err().kind(),
        utils::ErrorKind::Internal
    );
}

#[test]
fn a_scope_on_a_lane_polled_with_another_resource_fails_its_slices_internally() {
    let (tasks, _, log) = tasks();
    tasks.set_slice_scope(Lane::Gpu, |_: &mut String, slice| {
        slice(&mut String::new());
        Ok(())
    });
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.gpu(|_: &mut u32| 1).await });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    tasks.poll(Lane::Gpu, &mut 0u32, Budget::All);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(
        handle.try_output().unwrap().unwrap_err().kind(),
        utils::ErrorKind::Internal
    );
}

#[test]
fn a_lanes_scope_learns_that_its_slice_panicked() {
    let (tasks, _, log) = tasks();
    let ends = Arc::new(Mutex::new(Vec::new()));
    tasks.set_slice_scope(Lane::Gpu, {
        let ends = ends.clone();
        move |resource: &mut (), slice| {
            ends.lock().unwrap().push(slice(resource));
            Ok(())
        }
    });
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move {
        let _ = task.gpu(|_: &mut ()| -> u32 { panic!("boom") }).await;
        task.gpu(|_: &mut ()| 1).await
    });
    let handle = tasks.spawn(task).unwrap();
    for _ in 0..2 {
        poll_all(&tasks, Lane::Cpu);
        tasks.poll(Lane::Gpu, &mut (), Budget::All);
    }
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(handle.try_output().unwrap().unwrap(), 1);
    assert_eq!(*ends.lock().unwrap(), [SliceEnd::Panicked, SliceEnd::Ran]);
}

#[test]
fn a_scope_that_panics_fails_its_slice_and_the_lane_survives() {
    let (tasks, _, log) = tasks();
    tasks.set_slice_scope(Lane::Gpu, |_: &mut (), _| -> utils::Result<()> {
        panic!("scope boom")
    });
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|task| async move { task.gpu(|_: &mut ()| 1).await });
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    tasks.poll(Lane::Gpu, &mut (), Budget::All);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(
        handle.try_output().unwrap().unwrap_err().kind(),
        utils::ErrorKind::Internal
    );
}
