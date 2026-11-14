//! The harness every test file shares: a task whose policy is its fields, a
//! clock the test moves, a `Tasks` with no workers so every lane is polled by
//! hand. Scheduling is exercised without threads, except in `threads`, which
//! is about the threads themselves.

mod handles;
mod model;
mod registry;
mod scheduling;
mod slices;
#[cfg(not(target_arch = "wasm32"))]
mod threads;
mod triggers;

use crate::scheduler::Clock;
use crate::*;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use utils::Result;
use utils::lock;
use web_time::Instant;

pub(super) type Log = Arc<Mutex<Vec<&'static str>>>;
pub(super) type Body =
    Box<dyn FnOnce(TaskContext) -> Pin<Box<dyn Future<Output = Result<u32>> + Send>> + Send>;

/// A task whose policy is its fields. Logs its name when it starts, then
/// runs `body` if it has one.
pub(super) struct Probe {
    pub name: &'static str,
    pub family: Family,
    pub lane: Lane,
    pub deadline: Option<Duration>,
    pub when_unwanted: WhenUnwanted,
    pub in_perform: InPerform,
    pub key: Option<(TaskKey, KeyPolicy)>,
    pub log: Log,
    pub body: Option<Body>,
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

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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

    fn when_unwanted(&self) -> WhenUnwanted {
        self.when_unwanted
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

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        self.key.clone()
    }

    async fn run(self, task: TaskContext) -> Result<u32> {
        lock(&self.log).push(self.name);
        match self.body {
            Some(body) => body(task).await,
            None => Ok(1),
        }
    }
}

pub(super) fn probe(name: &'static str, family: Family, log: &Log) -> Probe {
    Probe {
        name,
        family,
        lane: Lane::Cpu,
        deadline: None,
        when_unwanted: WhenUnwanted::Continue,
        in_perform: InPerform::Continue,
        key: None,
        log: log.clone(),
        body: None,
    }
}

pub(super) fn body<F: Future<Output = Result<u32>> + Send + 'static>(
    callback: impl FnOnce(TaskContext) -> F + Send + 'static,
) -> Option<Body> {
    Some(Box::new(move |task| Box::pin(callback(task))))
}

pub(super) struct TestClock(Arc<Mutex<Instant>>);

impl TestClock {
    fn new() -> (Self, Clock) {
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock = now.clone();
        (Self(now), Arc::new(move || *lock(&clock)))
    }

    pub fn advance(&self, by: Duration) {
        *lock(&self.0) += by;
    }

    pub fn now(&self) -> Instant {
        *lock(&self.0)
    }
}

/// No workers: the test polls every lane itself.
pub(super) fn tasks() -> (Tasks, TestClock, Log) {
    let (test_clock, clock) = TestClock::new();
    let tasks = Tasks::with_clock(
        Config {
            cpu_workers: 0,
            blocking_workers: 0,
            worker_stack_size: None,
        },
        clock,
    )
    .unwrap();
    (tasks, test_clock, Arc::new(Mutex::new(Vec::new())))
}

/// Polls `lane` until a poll runs nothing: what one `Budget::All` poll would
/// do if it also ran what it queued. Bounded, so a task that yields forever
/// fails the test instead of hanging it.
pub(super) fn poll_all(tasks: &Tasks, lane: Lane) -> PollOutcome {
    let mut total = PollOutcome {
        ran: 0,
        remaining: 0,
    };
    for _ in 0..100 {
        let outcome = tasks.poll(lane, &mut (), Budget::All);
        total.ran += outcome.ran;
        total.remaining = outcome.remaining;
        if outcome.ran == 0 {
            return total;
        }
    }
    panic!("the {lane:?} lane never runs dry");
}

pub(super) fn logged(log: &Log) -> Vec<&'static str> {
    lock(log).clone()
}
