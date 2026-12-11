//! Running: queuing an entry on its lane, polling a lane within a budget,
//! one poll of an entry, and the worker threads that poll the Cpu and
//! Blocking lanes.

use super::{Budget, Inner, PollOutcome, RanEntry, Wake};
use crate::queue::Entry;
use crate::record::Record;
use crate::slice::SliceRun;
use crate::{Lane, TaskState};
use async_task::Runnable;
use std::any::Any;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[cfg(not(target_arch = "wasm32"))]
use super::Config;
#[cfg(not(target_arch = "wasm32"))]
use crate::queue::{Lanes, Waited};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Weak;
#[cfg(not(target_arch = "wasm32"))]
use utils::{Result, ResultExt};
use utils::{internal_error, lock, panic_message};
use web_time::Instant;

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
        runnable.metadata().set_state_if_live(TaskState::Queued);
        self.enqueue(Entry::Future(runnable));
    }

    pub(super) fn enqueue(&self, entry: Entry) {
        if self.shutdown.load(Ordering::Relaxed) {
            // Nothing will poll it.
            entry.discard();
            return;
        }
        let lane = entry.lane();
        self.lanes.get(lane).push(entry);
        if let Some(hook) = self.wake_hook.get() {
            hook(Wake::LaneGotWork(lane));
        }
    }

    pub(super) fn poll(&self, lane: Lane, resource: &mut dyn Any, budget: Budget) -> PollOutcome {
        let queue = self.lanes.get(lane);
        let started = self.now();
        let present = queue.len();
        let mut ran = Vec::new();
        loop {
            let exhausted = match budget {
                Budget::Count(count) => ran.len() >= count,
                Budget::Time(time) => {
                    !ran.is_empty() && self.now().saturating_duration_since(started) >= time
                }
                Budget::All => ran.len() >= present,
            };
            if exhausted {
                break;
            }
            let Ok(entry) = queue.pop_ready(self.now(), self.is_perform()) else {
                break;
            };
            let kind = entry.kind();
            let wall_clock_start = Instant::now();
            self.run_entry(entry, resource);
            ran.push(RanEntry {
                kind,
                took: wall_clock_start.elapsed(),
            });
        }
        PollOutcome {
            ran,
            remaining: queue.len(),
        }
    }

    /// One poll of a future, or one slice. Each turns the cancelled flag into
    /// its own `Cancelled` output, so a cancelled entry runs like any other.
    pub(super) fn run_entry(&self, entry: Entry, resource: &mut dyn Any) {
        match entry {
            Entry::Future(runnable) => {
                let _scope = task_scope(runnable.metadata());
                self.poll_future(runnable);
            }
            // The closure catches what panics in it, the lane's scope
            // included, and answers its handle with it.
            Entry::Slice { task, slice, work } => {
                let _scope = task_scope(&task);
                slice.began(self.now());
                work(SliceRun {
                    cancelled: task.is_slice_cancelled(&slice),
                    resource,
                    scope: self.lanes.get(slice.lane).scope(),
                });
                task.remove_slice(slice.number);
            }
        }
    }

    fn poll_future(&self, runnable: Runnable<Arc<Record>>) {
        let record = runnable.metadata().clone();
        let began = self.now();
        let poll_epoch = record.start_poll(began);
        let previous = CURRENT.with(|current| current.replace(Some(record.clone())));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            runnable.run();
        }));
        CURRENT.with(|current| current.replace(previous));
        record.ended_poll(self.now().saturating_duration_since(began));
        match outcome {
            // Not rescheduled during its run: it awaits something.
            Ok(()) => record.poll_returned_pending(poll_epoch),
            // The wrapper catches a panic in the task's own poll; one that
            // reaches here came from a destructor or from `async-task`, and
            // the task is unusable.
            Err(panic) => self.finish(
                &record,
                TaskState::Failed,
                Some(internal_error!("panicked: {}", panic_message(&*panic))),
            ),
        }
    }

    /// Workers first, then every live task is cancelled: its wake lands in
    /// `enqueue`, which drops it (the flag is set), so no future outlives
    /// the shutdown - not even one awaiting something that never fires.
    pub(super) fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.lanes.close_all();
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
                let mut builder = std::thread::Builder::new()
                    .name(format!("tasks-{lane:?}-{index}").to_lowercase());
                if let Some(stack_size) = config.worker_stack_size {
                    builder = builder.stack_size(stack_size);
                }
                let worker = builder
                    .spawn(move || worker_loop(inner, lanes, lane))
                    .context("could not start a task worker thread")?;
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
                if let Waited::Closed = queue.wait(idle, now) {
                    return;
                }
            }
        }
    }
}

/// The timing scope of one poll or slice: by its task's kind in the
/// statistics, chained by its id in the trace (`guidelines/profiling.md`).
fn task_scope(record: &Record) -> tracing::span::EnteredSpan {
    tracing::info_span!("task", kind = record.policy.kind, task = record.id.0).entered()
}
