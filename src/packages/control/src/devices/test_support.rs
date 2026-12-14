//! What the device tests share: a scheduler whose clock the test moves.

use std::sync::{Arc, Mutex};
use tasks::{Budget, Config, Lane, Tasks};
use utils::lock;
use web_time::Instant;

/// A scheduler with no workers and a clock the test moves, and the clock.
pub(super) fn tasks() -> (Tasks, Arc<Mutex<Instant>>) {
    let now = Arc::new(Mutex::new(Instant::now()));
    let tasks = Tasks::with_clock(
        Config {
            cpu_workers: 0,
            blocking_workers: 0,
            worker_stack_size: None,
        },
        Arc::new({
            let now = now.clone();
            move || *lock(&now)
        }),
    )
    .unwrap();
    (tasks, now)
}

/// Runs whatever is due on the lanes the device tasks use, until they run dry.
pub(super) fn run_due(tasks: &Tasks) {
    for _ in 0..10 {
        let ran = [Lane::Cpu, Lane::Blocking]
            .into_iter()
            .map(|lane| tasks.poll(lane, &mut (), Budget::All).ran.len())
            .sum::<usize>();
        if ran == 0 {
            return;
        }
    }
    panic!("the lanes never run dry");
}
