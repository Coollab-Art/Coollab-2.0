use super::*;
use utils::lock;
use utils::user_error;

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
    cancelled.when_unwanted = WhenUnwanted::Cancel;
    drop(tasks.spawn(cancelled).unwrap());
    let mut detached = probe("detached", Family::Visible, &log);
    detached.when_unwanted = WhenUnwanted::Continue;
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
fn a_dedup_task_outlives_the_first_handle_while_another_awaits_it() {
    let (tasks, _, log) = tasks();
    let key = || Some((TaskKey("thumbnail/7".to_owned()), KeyPolicy::Dedup));
    let spawn = |name| {
        let mut task = probe(name, Family::Visible, &log);
        task.when_unwanted = WhenUnwanted::Cancel;
        task.key = key();
        tasks.spawn(task).unwrap()
    };
    let first = spawn("first");
    let second = spawn("second");
    drop(first);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(second.try_output().unwrap().unwrap(), 1);
    // With the last handle gone, the task is nobody's and is cancelled.
    let third = spawn("third");
    let fourth = spawn("fourth");
    drop(third);
    drop(fourth);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["first"]);
}

/// Detaching makes the task its own interest, so no later handle drop
/// cancels it - not even the last joiner's.
#[test]
fn a_detached_dedup_task_outlives_every_other_handle() {
    let (tasks, _, log) = tasks();
    let spawn = |name| {
        let mut task = probe(name, Family::Visible, &log);
        task.when_unwanted = WhenUnwanted::Cancel;
        task.key = Some((TaskKey("thumbnail/7".to_owned()), KeyPolicy::Dedup));
        task.body = body(|task| async move {
            task.yield_now().await;
            Ok(1)
        });
        tasks.spawn(task).unwrap()
    };
    let first = spawn("first");
    let second = spawn("second");
    first.detach();
    drop(second);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["first"]);
    assert!(
        tasks
            .snapshot()
            .iter()
            .all(|info| info.state == TaskState::Done)
    );
}

#[test]
fn an_error_is_shared_by_every_dedup_handle_and_keeps_its_classification() {
    let (tasks, _, log) = tasks();
    let spawn = |name, body: Option<Body>| {
        let mut task = probe(name, Family::Visible, &log);
        task.key = Some((TaskKey("same".to_owned()), KeyPolicy::Dedup));
        task.body = body;
        tasks.spawn(task).unwrap()
    };
    let first = spawn(
        "first",
        body(|_| async { Err(utils::internal_error!("bug")) }),
    );
    let second = spawn("second", None);
    poll_all(&tasks, Lane::Cpu);
    for handle in [&first, &second] {
        let error = handle.try_output().unwrap().unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
        assert!(!is_cancelled(&error));
    }
    let third = spawn("third", body(|_| std::future::pending()));
    let fourth = spawn("fourth", None);
    poll_all(&tasks, Lane::Cpu);
    third.cancel();
    poll_all(&tasks, Lane::Cpu);
    assert!(is_cancelled(&fourth.try_output().unwrap().unwrap_err()));
}

#[test]
fn a_key_is_per_output_type() {
    #[derive(Debug)]
    struct Other;
    impl Task for Other {
        type Output = String;
        fn name(&self) -> String {
            "other".to_owned()
        }

        fn kind(&self) -> &'static str {
            utils::short_type_name::<Self>()
        }
        fn family(&self) -> Family {
            Family::Visible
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
            Visibility::Invisible
        }
        fn in_perform(&self) -> InPerform {
            InPerform::Continue
        }
        fn on_app_quit(&self) -> OnQuit {
            OnQuit::Cancel
        }

        fn user_cancel(&self) -> UserCancel {
            UserCancel::Allowed
        }
        fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
            Some((TaskKey("same".to_owned()), KeyPolicy::Dedup))
        }
        async fn run(self, _: TaskContext) -> Result<String> {
            Ok(String::new())
        }
    }
    let (tasks, _, log) = tasks();
    let mut task = probe("probe", Family::Visible, &log);
    task.key = Some((TaskKey("same".to_owned()), KeyPolicy::Dedup));
    let probe = tasks.spawn(task).unwrap();
    // Another output type is not "the same work": its own task, not a join.
    let other = tasks.spawn(Other).unwrap();
    assert_ne!(other.id(), probe.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(other.try_output().unwrap().unwrap(), "");
    assert_eq!(probe.try_output().unwrap().unwrap(), 1);
}

#[test]
fn a_key_is_free_again_once_its_task_is_cancelled() {
    let (tasks, _, log) = tasks();
    let spawn = |name| {
        let mut task = probe(name, Family::Visible, &log);
        task.key = Some((TaskKey("same".to_owned()), KeyPolicy::Dedup));
        tasks.spawn(task).unwrap()
    };
    let first = spawn("first");
    first.cancel();
    let second = spawn("second");
    assert_ne!(first.id(), second.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["second"]);
}

#[test]
fn detach_keeps_a_cancel_policy_task_running() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.when_unwanted = WhenUnwanted::Cancel;
    tasks.spawn(task).unwrap().detach();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["task"]);
}

/// A parent that spawns a child task with `child_policy`, keeps its handle,
/// and then awaits forever.
fn parent_of(log: &Log, child_policy: WhenUnwanted) -> Probe {
    let mut parent = probe("parent", Family::Visible, log);
    let child_log = log.clone();
    parent.body = body(move |task| async move {
        let mut child = probe("child", Family::Visible, &child_log);
        child.when_unwanted = child_policy;
        child.body = body(|_| std::future::pending());
        let _child = task.spawn(child)?;
        std::future::pending::<()>().await;
        Ok(1)
    });
    parent
}

/// A parent's interest in its child goes with the parent: a child nothing
/// else wants is cancelled with it, one that is its own interest (`Continue`)
/// goes on.
#[test]
fn cancelling_a_parent_withdraws_its_interest_from_its_children() {
    for (policy, expected) in [
        (WhenUnwanted::Cancel, TaskState::Cancelled),
        (WhenUnwanted::Continue, TaskState::Waiting),
    ] {
        let (tasks, _, log) = tasks();
        let parent = tasks.spawn(parent_of(&log, policy)).unwrap();
        poll_all(&tasks, Lane::Cpu);
        assert_eq!(logged(&log), ["parent", "child"]);
        let children = tasks.info(parent.id()).unwrap().children;
        assert_eq!(children.len(), 1);
        assert_eq!(tasks.info(children[0]).unwrap().parent, Some(parent.id()));
        tasks.cancel(parent.id());
        poll_all(&tasks, Lane::Cpu);
        assert_eq!(tasks.info(children[0]).unwrap().state, expected);
    }
}

#[test]
fn a_child_nothing_else_wants_is_cancelled_when_its_parent_fails() {
    let (tasks, _, log) = tasks();
    let mut parent = probe("parent", Family::Visible, &log);
    let child_log = log.clone();
    parent.body = body(move |task| async move {
        let mut child = probe("child", Family::Visible, &child_log);
        child.when_unwanted = WhenUnwanted::Cancel;
        child.body = body(|_| std::future::pending());
        drop(task.spawn(child)?);
        Err(user_error!("the parent failed"))
    });
    let parent = tasks.spawn(parent).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(parent.id()).unwrap().state, TaskState::Failed);
    let child = tasks.info(parent.id()).unwrap().children[0];
    assert_eq!(tasks.info(child).unwrap().state, TaskState::Cancelled);
}

/// The thumbnail key a batch and a menu both ask for.
fn thumbnail_key() -> Option<(TaskKey, KeyPolicy)> {
    Some((TaskKey("thumbnail/7".to_owned()), KeyPolicy::Dedup))
}

/// A batch spawns the shared thumbnail as its child, then does with the
/// handle what `then` says.
fn batch_of(log: &Log, then: fn(TaskHandle<u32>) -> Body) -> Probe {
    let mut batch = probe("batch", Family::Background, log);
    let child_log = log.clone();
    batch.body = body(move |task| async move {
        let mut thumbnail = probe("thumbnail", Family::Visible, &child_log);
        thumbnail.when_unwanted = WhenUnwanted::Cancel;
        thumbnail.key = thumbnail_key();
        thumbnail.body = body(|_| std::future::pending());
        let thumbnail = task.spawn(thumbnail)?;
        then(thumbnail)(task).await
    });
    batch
}

/// The menu joining the thumbnail in flight.
fn menu_joins(tasks: &Tasks, log: &Log) -> TaskHandle<u32> {
    let mut wanted = probe("menu", Family::Visible, log);
    wanted.when_unwanted = WhenUnwanted::Cancel;
    wanted.key = thumbnail_key();
    tasks.spawn(wanted).unwrap()
}

#[test]
fn cancelling_a_batch_leaves_the_thumbnail_a_menu_still_awaits() {
    let (tasks, _, log) = tasks();
    let batch = tasks
        .spawn(batch_of(&log, |thumbnail| {
            Box::new(move |_| Box::pin(thumbnail))
        }))
        .unwrap();
    // The batch runs, spawns the thumbnail and awaits it.
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    let menu = menu_joins(&tasks, &log);
    let thumbnail = menu.id();
    assert_ne!(thumbnail, batch.id());
    tasks.cancel(batch.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(batch.id()).unwrap().state, TaskState::Cancelled);
    assert_eq!(tasks.info(thumbnail).unwrap().state, TaskState::Waiting);
    // The menu was the last to want it.
    drop(menu);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(thumbnail).unwrap().state, TaskState::Cancelled);
}

#[test]
fn a_batch_dropping_its_handle_leaves_the_thumbnail_a_menu_still_awaits() {
    let (tasks, _, log) = tasks();
    let batch = tasks
        .spawn(batch_of(&log, |thumbnail| {
            Box::new(move |task| {
                Box::pin(async move {
                    task.yield_now().await;
                    drop(thumbnail);
                    Ok(1)
                })
            })
        }))
        .unwrap();
    // The batch runs, spawns the thumbnail and yields.
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    let menu = menu_joins(&tasks, &log);
    let thumbnail = menu.id();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(batch.id()).unwrap().state, TaskState::Done);
    assert_eq!(tasks.info(thumbnail).unwrap().state, TaskState::Waiting);
    drop(menu);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(thumbnail).unwrap().state, TaskState::Cancelled);
}

#[test]
fn a_boost_falls_once_its_awaiter_is_gone() {
    let (tasks, _, log) = tasks();
    let mut awaited = probe("awaited", Family::Background, &log);
    awaited.body = body(|_| std::future::pending());
    let awaited = tasks.spawn(awaited).unwrap();
    let awaited_id = awaited.id();
    let mut awaiter = probe("awaiter", Family::Awaited, &log);
    awaiter.body = body(move |_| awaited);
    let awaiter = tasks.spawn(awaiter).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(
        tasks.info(awaited_id).unwrap().effective_family,
        Family::Awaited
    );
    tasks.cancel(awaiter.id());
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(awaited_id).unwrap().state, TaskState::Waiting);
    assert_eq!(
        tasks.info(awaited_id).unwrap().effective_family,
        Family::Background
    );
}

#[test]
fn an_unawaited_child_outlives_a_done_parent_as_its_own_handle_policy_says() {
    let (tasks, _, log) = tasks();
    let mut parent = probe("parent", Family::Visible, &log);
    let child_log = log.clone();
    parent.body = body(move |task| async move {
        for (name, policy) in [
            ("kept", WhenUnwanted::Continue),
            ("dropped", WhenUnwanted::Cancel),
        ] {
            let mut child = probe(name, Family::Visible, &child_log);
            child.when_unwanted = policy;
            // Both handles drop with the parent's run.
            let _handle = task.spawn(child)?;
        }
        Ok(1)
    });
    let parent = tasks.spawn(parent).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(parent.id()).unwrap().state, TaskState::Done);
    assert_eq!(logged(&log), ["parent", "kept"]);
}

#[test]
fn a_failing_child_does_not_fail_the_parent_that_awaits_it() {
    let (tasks, _, log) = tasks();
    let mut parent = probe("parent", Family::Visible, &log);
    let child_log = log.clone();
    parent.body = body(move |task| async move {
        let mut child = probe("child", Family::Visible, &child_log);
        child.body = body(|_| async { Err(user_error!("the child failed")) });
        match task.spawn(child)?.await {
            Ok(value) => Ok(value),
            Err(_) => Ok(99),
        }
    });
    let parent = tasks.spawn(parent).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(parent.try_output().unwrap().unwrap(), 99);
}

#[test]
fn a_boost_follows_a_chain_of_awaiters() {
    let (tasks, _, log) = tasks();
    let last = tasks
        .spawn(probe("last", Family::Background, &log))
        .unwrap();
    let mut middle = probe("middle", Family::Background, &log);
    middle.body = body(move |_| last);
    let middle = tasks.spawn(middle).unwrap();
    tasks
        .spawn(probe("visible", Family::Visible, &log))
        .unwrap();
    let mut first = probe("first", Family::Awaited, &log);
    first.body = body(move |_| middle);
    tasks.spawn(first).unwrap();
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["first", "middle", "last", "visible"]);
}

#[test]
fn cancelling_an_awaiter_drops_its_handle_so_the_awaited_task_follows_its_own_policy() {
    for (policy, expected) in [
        (WhenUnwanted::Cancel, TaskState::Cancelled),
        (WhenUnwanted::Continue, TaskState::Done),
    ] {
        let (tasks, _, log) = tasks();
        let mut awaited = probe("awaited", Family::Background, &log);
        awaited.when_unwanted = policy;
        awaited.body = body(|task| async move {
            task.yield_now().await;
            Ok(1)
        });
        let awaited = tasks.spawn(awaited).unwrap();
        let awaited_id = awaited.id();
        let mut awaiter = probe("awaiter", Family::Awaited, &log);
        awaiter.body = body(move |_| awaited);
        let awaiter = tasks.spawn(awaiter).unwrap();
        // The awaiter runs and awaits; the awaited one has yielded once.
        tasks.poll(Lane::Cpu, &mut (), Budget::Count(2));
        tasks.cancel(awaiter.id());
        poll_all(&tasks, Lane::Cpu);
        assert_eq!(tasks.info(awaited_id).unwrap().state, expected);
    }
}

#[test]
fn a_child_task_is_due_when_its_parent_is() {
    let (tasks, clock, log) = tasks();
    let mut parent = probe("parent", Family::Background, &log);
    parent.deadline = Some(Duration::from_millis(10));
    let child_log = log.clone();
    parent.body = body(move |task| async move {
        let mut child = probe("child", Family::Background, &child_log);
        child.body = body(|_| async { Ok(1) });
        task.spawn(child)?.await
    });
    tasks.spawn(parent).unwrap();
    tasks.poll(Lane::Cpu, &mut (), Budget::Count(1));
    tasks
        .spawn(probe("awaited", Family::Awaited, &log))
        .unwrap();
    clock.advance(Duration::from_millis(20));
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["parent", "child", "awaited"]);
    let child = tasks
        .snapshot()
        .into_iter()
        .find(|info| info.name == "child")
        .unwrap();
    assert_eq!(child.timing.missed_deadline_by_ms, Some(10));
}

/// A waker that drops the handle it was registered from: what an awaiter
/// does when the output it waited for lands and it has no more use for the
/// handle. Runs inside the task's own finish, before the registry has
/// forgotten the task.
struct DropsHandleOnWake(Mutex<Option<TaskHandle<u32>>>);

impl std::task::Wake for DropsHandleOnWake {
    fn wake(self: Arc<Self>) {
        drop(lock(&self.0).take());
    }
}

#[test]
fn a_handle_dropped_by_the_wake_of_its_output_does_not_cancel_what_the_task_left_running() {
    let (tasks, _, log) = tasks();
    let mut parent = probe("parent", Family::Visible, &log);
    parent.when_unwanted = WhenUnwanted::Cancel;
    let child_log = log.clone();
    parent.body = body(move |task| async move {
        let mut child = probe("child", Family::Visible, &child_log);
        child.when_unwanted = WhenUnwanted::Continue;
        child.body = body(|_| std::future::pending());
        task.spawn(child)?.detach();
        Ok(1)
    });
    let mut parent = tasks.spawn(parent).unwrap();
    let parent_id = parent.id();
    let awaiter = Arc::new(DropsHandleOnWake(Mutex::new(None)));
    let waker = std::task::Waker::from(awaiter.clone());
    assert!(
        Pin::new(&mut parent)
            .poll(&mut std::task::Context::from_waker(&waker))
            .is_pending()
    );
    *lock(&awaiter.0) = Some(parent);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(logged(&log), ["parent", "child"]);
    assert_eq!(tasks.info(parent_id).unwrap().state, TaskState::Done);
    // The handle went as the output landed, with the parent `Done` already:
    // nothing to cancel, so the child it detached is still waiting.
    let child = tasks.info(parent_id).unwrap().children[0];
    assert_eq!(tasks.info(child).unwrap().state, TaskState::Waiting);
}

/// A waker that polls the handle again from inside the wake, which
/// registers itself on the output slot the wake is being sent from.
struct PollsAgainOnWake(Mutex<Option<TaskHandle<u32>>>);

impl std::task::Wake for PollsAgainOnWake {
    fn wake(self: Arc<Self>) {
        if let Some(handle) = lock(&self.0).as_mut() {
            let waker = std::task::Waker::noop();
            let poll = Pin::new(handle).poll(&mut std::task::Context::from_waker(waker));
            assert!(poll.is_ready());
        }
    }
}

#[test]
fn an_awaiter_may_poll_its_handle_again_from_inside_its_wake() {
    let (tasks, _, log) = tasks();
    let mut handle = tasks.spawn(probe("task", Family::Visible, &log)).unwrap();
    let awaiter = Arc::new(PollsAgainOnWake(Mutex::new(None)));
    let waker = std::task::Waker::from(awaiter.clone());
    assert!(
        Pin::new(&mut handle)
            .poll(&mut std::task::Context::from_waker(&waker))
            .is_pending()
    );
    *lock(&awaiter.0) = Some(handle);
    // On its own thread with a timeout: the failure mode is the output
    // slot's waker lock taken twice, which hangs rather than panics.
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("poller".into())
        .spawn(move || {
            poll_all(&tasks, Lane::Cpu);
            let _ = done.send(());
        })
        .unwrap();
    assert!(
        finished.recv_timeout(Duration::from_secs(5)).is_ok(),
        "waking the awaiter deadlocked"
    );
}

/// Nobody cancelled the parent: it failed, for want of a child someone
/// cancelled. Its own cancel still reads as one.
#[test]
fn a_parent_whose_awaited_child_was_cancelled_fails() {
    let (tasks, _, log) = tasks();
    let child_log = log.clone();
    let mut parent = probe("parent", Family::Visible, &log);
    parent.body = body(move |task| async move {
        let mut child = probe("child", Family::Visible, &child_log);
        child.body = body(|_| std::future::pending());
        task.spawn(child)?.await
    });
    let parent = tasks.spawn(parent).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let child = tasks
        .snapshot()
        .into_iter()
        .find(|info| info.name == "child")
        .unwrap();

    tasks.cancel(child.id);
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(tasks.info(child.id).unwrap().state, TaskState::Cancelled);
    let Some(TaskEnd::Failed(error)) = parent.try_end() else {
        panic!("the parent failed for want of its child");
    };
    assert!(is_cancelled(&error));
}

#[test]
fn try_end_answers_only_once_the_task_is_terminal() {
    let (tasks, _, log) = tasks();
    let handle = Arc::new(Mutex::new(
        tasks.spawn(probe("task", Family::Visible, &log)).unwrap(),
    ));
    /// Woken by the output landing, which happens before the record turns
    /// terminal: the one moment `try_output` and `try_end` disagree.
    struct Observer {
        handle: Arc<Mutex<TaskHandle<u32>>>,
        seen: Mutex<Option<(bool, bool)>>,
    }
    impl std::task::Wake for Observer {
        fn wake(self: Arc<Self>) {
            let handle = lock(&self.handle);
            *lock(&self.seen) = Some((handle.try_output().is_some(), handle.try_end().is_some()));
        }
    }
    let observer = Arc::new(Observer {
        handle: handle.clone(),
        seen: Mutex::new(None),
    });
    let waker = std::task::Waker::from(observer.clone());
    assert!(
        Pin::new(&mut *lock(&handle))
            .poll(&mut std::task::Context::from_waker(&waker))
            .is_pending()
    );
    poll_all(&tasks, Lane::Cpu);
    assert_eq!(*lock(&observer.seen), Some((true, false)));
    assert!(matches!(lock(&handle).try_end(), Some(TaskEnd::Done(1))));
}

#[test]
fn a_task_cancelled_itself_ends_cancelled() {
    let (tasks, _, log) = tasks();
    let mut task = probe("task", Family::Visible, &log);
    task.body = body(|_| std::future::pending());
    let handle = tasks.spawn(task).unwrap();
    poll_all(&tasks, Lane::Cpu);
    handle.cancel();
    poll_all(&tasks, Lane::Cpu);
    assert!(matches!(handle.try_end(), Some(TaskEnd::Cancelled)));
}

/// An output that cannot be cloned, as an instantiated function is.
#[derive(Debug)]
struct Unique(u32);

#[derive(Debug)]
struct MakeUnique;

impl Task for MakeUnique {
    type Output = Unique;

    fn name(&self) -> String {
        "make unique".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    fn family(&self) -> Family {
        Family::Visible
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        Some((TaskKey("unique".to_owned()), KeyPolicy::Dedup))
    }

    async fn run(self, _: TaskContext) -> Result<Unique> {
        Ok(Unique(7))
    }
}

#[test]
fn a_handle_nobody_shares_takes_an_output_that_cannot_be_cloned() {
    let (tasks, _, _) = tasks();
    let handle = tasks.spawn(MakeUnique).unwrap();
    assert!(handle.try_take_end().is_none());
    poll_all(&tasks, Lane::Cpu);
    let Some(TaskEnd::Done(Unique(value))) = handle.try_take_end() else {
        panic!("the output is there to take");
    };
    assert_eq!(value, 7);
    // Taken once: a second take is a bug of the caller's.
    let Some(TaskEnd::Failed(error)) = handle.try_take_end() else {
        panic!("the output is gone");
    };
    assert_eq!(error.kind(), utils::ErrorKind::Internal);
}

#[test]
fn taking_from_a_shared_handle_fails_and_leaves_the_output() {
    let (tasks, _, _) = tasks();
    let first = tasks.spawn(MakeUnique).unwrap();
    let second = tasks.spawn(MakeUnique).unwrap();
    poll_all(&tasks, Lane::Cpu);
    let Some(TaskEnd::Failed(error)) = first.try_take_end() else {
        panic!("another handle shares the task");
    };
    assert_eq!(error.kind(), utils::ErrorKind::Internal);
    drop(first);
    assert!(matches!(
        second.try_take_end(),
        Some(TaskEnd::Done(Unique(7)))
    ));
}
