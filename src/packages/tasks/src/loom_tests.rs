//! Model checking of the thread handshakes, with `loom` exploring every
//! interleaving: a worker going to sleep against a push or the shutdown, and a poll storing
//! its waker against a cancel. Compiled only with `--cfg loom`, which swaps
//! the primitives in `sync` for `loom`'s; run with
//! `RUSTFLAGS="--cfg loom" cargo test -p tasks --release`.

use crate::queue::{Entry, LaneQueue, Waited};
use crate::record::{Policy, Record, Schedule};
use crate::{Lane, TaskId};
use loom::thread;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Wake, Waker};
use web_time::Instant;

fn record(now: Instant) -> Arc<Record> {
    Arc::new(Record::new(
        TaskId(1),
        "task".to_owned(),
        String::new(),
        None,
        Policy::for_test(),
        Schedule {
            ready_at: now,
            deadline_at: None,
        },
        now,
    ))
}

/// A worker that finds the lane empty and goes to sleep, against a push.
/// A lost notification leaves the worker asleep with the entry queued, which
/// loom reports as a deadlock.
#[test]
fn a_worker_never_sleeps_through_a_push() {
    loom::model(|| {
        let queue = Arc::new(LaneQueue::default());
        let now = Instant::now();
        let worker = thread::spawn({
            let queue = queue.clone();
            move || {
                loop {
                    match queue.pop_ready(now, false) {
                        Ok(_) => return,
                        Err(idle) => {
                            queue.wait(idle, now);
                        }
                    }
                }
            }
        });
        let pusher = thread::spawn(move || {
            let task = record(now);
            queue.push(Entry::Slice {
                slice: task.add_slice(Lane::Cpu, now),
                task,
                work: Box::new(|_| {}),
            });
        });
        worker.join().unwrap();
        pusher.join().unwrap();
    });
}

/// A worker that finds the lane empty and goes to sleep, against the
/// shutdown closing it. Missed, the worker sleeps forever and the shutdown's
/// join of it with it, which loom reports as a deadlock: what held CI's unit
/// tests until the job timed out (`CI Failures.md`).
#[test]
fn a_worker_never_sleeps_through_a_close() {
    loom::model(|| {
        let queue = Arc::new(LaneQueue::default());
        let now = Instant::now();
        let worker = thread::spawn({
            let queue = queue.clone();
            move || {
                loop {
                    match queue.pop_ready(now, false) {
                        Ok(_) => unreachable!("nothing is pushed"),
                        Err(idle) => {
                            if let Waited::Closed = queue.wait(idle, now) {
                                return;
                            }
                        }
                    }
                }
            }
        });
        let closer = thread::spawn(move || queue.close());
        worker.join().unwrap();
        closer.join().unwrap();
    });
}

struct Flag(AtomicBool);

impl Wake for Flag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A poll storing its waker against a cancel: either the poll sees the
/// cancellation, or the cancel finds the waker and wakes it. Neither, and
/// the task would wait for a wake that never comes.
#[test]
fn a_cancel_is_seen_by_the_poll_or_wakes_it() {
    loom::model(|| {
        let now = Instant::now();
        let record = record(now);
        let flag = Arc::new(Flag(AtomicBool::new(false)));
        let poller = thread::spawn({
            let record = record.clone();
            let waker = Waker::from(flag.clone());
            move || record.store_waker_unless_cancelled(&waker)
        });
        let canceller = thread::spawn(move || record.cancel());
        let saw_cancel = poller.join().unwrap();
        canceller.join().unwrap();
        assert!(saw_cancel || flag.0.load(Ordering::SeqCst));
    });
}
