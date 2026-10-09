//! Running: queuing an entry on its lane, polling a lane within a budget,
//! one poll of an entry, and the worker threads that poll the Cpu and
//! Blocking lanes.

use super::{Budget, Inner, PollOutcome};
use crate::context::panic_message;
use crate::queue::{Entry, Work};
use crate::record::Record;
use crate::{Lane, TaskState};
use async_task::Runnable;
use std::any::Any;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[cfg(not(target_arch = "wasm32"))]
use super::Config;
#[cfg(not(target_arch = "wasm32"))]
use crate::queue::Lanes;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Weak;
#[cfg(not(target_arch = "wasm32"))]
use utils::Result;
use utils::lock;

thread_local! {
    /// The task being polled on this thread, so a handle awaited from inside
    /// it knows who its awaiter is.
    static CURRENT: RefCell<Option<Arc<Record>>> = const { RefCell::new(None) };
}

pub(crate) fn current_record() -> Option<Arc<Record>> {
    CURRENT.with(|current| current.borrow().clone())
}

impl Inner {
    pub(super) fn enqueue_future(&self, runnable: Runnable<Arc<Record>>) {
        let record = runnable.metadata().clone();
        record.set_state_if_live(TaskState::Queued);
        self.enqueue(Entry {
            record,
            work: Work::Future(runnable),
        });
    }

    pub(super) fn enqueue(&self, entry: Entry) {
        if self.shutdown.load(Ordering::Relaxed) {
            // Nothing will poll it; dropping it drops the future or the slice.
            entry.record.set_state_if_live(TaskState::Cancelled);
            entry.record.forget_waker();
            return;
        }
        let lane = entry.record.lane();
        self.lanes.get(lane).push(entry);
        if let Some(hook) = self.wake_hook.get() {
            hook(lane);
        }
    }

    pub(super) fn poll(&self, lane: Lane, resource: &mut dyn Any, budget: Budget) -> PollOutcome {
        let queue = self.lanes.get(lane);
        let started = self.now();
        let present = queue.len();
        let mut ran = 0;
        loop {
            let exhausted = match budget {
                Budget::Count(count) => ran >= count,
                Budget::Time(time) => {
                    ran > 0 && self.now().saturating_duration_since(started) >= time
                }
                Budget::All => ran >= present,
            };
            if exhausted {
                break;
            }
            let Ok(entry) = queue.pop_ready(self.now(), self.is_perform()) else {
                break;
            };
            self.run_entry(entry, resource);
            ran += 1;
        }
        PollOutcome {
            ran,
            remaining: queue.len(),
        }
    }

    /// One poll of a future, or one slice. Each turns the cancelled flag into
    /// its own `Cancelled` output, so a cancelled entry runs like any other.
    pub(super) fn run_entry(&self, entry: Entry, resource: &mut dyn Any) {
        let Entry { record, work } = entry;
        let began = self.now();
        record.set_state_if_live(TaskState::Running);
        record.began_poll(began);
        let previous = CURRENT.with(|current| current.replace(Some(record.clone())));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match work {
            Work::Future(runnable) => {
                runnable.run();
            }
            Work::Slice(run) => run(resource),
        }));
        CURRENT.with(|current| current.replace(previous));
        record.ended_poll(self.now().saturating_duration_since(began));
        match outcome {
            // Not rescheduled during its run: it awaits something.
            Ok(()) => record.transition(TaskState::Running, TaskState::Waiting),
            // The wrapper catches a panic in the task's own poll; one that
            // reaches here came from a destructor or from `async-task`, and
            // the task is unusable.
            Err(panic) => self.finish(
                &record,
                TaskState::Failed,
                Some(format!("panicked: {}", panic_message(&*panic))),
            ),
        }
    }

    /// Workers first, then every live task is cancelled: its wake lands in
    /// `enqueue`, which drops it (the flag is set), so no future outlives
    /// the shutdown - not even one awaiting something that never fires.
    pub(super) fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.lanes.notify_all();
        #[cfg(not(target_arch = "wasm32"))]
        for worker in std::mem::take(&mut *lock(&self.workers)) {
            let _ = worker.join();
        }
        let live: Vec<Arc<Record>> = lock(&self.live).values().cloned().collect();
        for record in live {
            record.cancel();
        }
        self.lanes.clear_all();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn start_workers(self: &Arc<Self>, config: Config) -> Result<()> {
        let pools = [
            (Lane::Cpu, config.cpu_workers),
            (Lane::Blocking, config.blocking_workers),
        ];
        for (lane, count) in pools {
            for index in 0..count {
                let inner = Arc::downgrade(self);
                let lanes = self.lanes.clone();
                let worker = std::thread::Builder::new()
                    .name(format!("tasks-{lane:?}-{index}").to_lowercase())
                    .spawn(move || worker_loop(inner, lanes, lane))
                    .map_err(|error| format!("could not start a task worker thread: {error}"))?;
                lock(&self.workers).push(worker);
            }
        }
        Ok(())
    }
}

/// A worker's life: run what is ready on its lane, sleep until something
/// is. Holds the registry only while awake, so it can go away.
#[cfg(not(target_arch = "wasm32"))]
fn worker_loop(inner: Weak<Inner>, lanes: Arc<Lanes>, lane: Lane) {
    let queue = lanes.get(lane);
    loop {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        if inner.shutdown.load(Ordering::Relaxed) {
            return;
        }
        let now = inner.now();
        match queue.pop_ready(now, inner.is_perform()) {
            Ok(entry) => inner.run_entry(entry, &mut ()),
            Err(idle) => {
                drop(inner);
                queue.wait(idle, now);
            }
        }
    }
}
