//! The primitives the scheduler's thread handshakes are built on - the lane
//! queue's lock and condvar, the record's state and cancelled flags - taken
//! from `loom` when compiled with `--cfg loom`, so `loom_tests` can explore
//! every interleaving of them. Everything else in the crate keeps `std`.

#[cfg(not(loom))]
pub(crate) use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
#[cfg(not(loom))]
pub(crate) use std::sync::{Mutex, MutexGuard};
// A browser has no worker to sleep on one.
#[cfg(all(not(loom), not(target_arch = "wasm32")))]
pub(crate) use std::sync::Condvar;

#[cfg(loom)]
pub(crate) use loom::sync::atomic::{AtomicBool, AtomicU8, Ordering};
#[cfg(loom)]
pub(crate) use loom::sync::{Condvar, Mutex, MutexGuard};

use std::sync::LockResult;

/// `mutex.lock()` with poisoning ignored, as `utils::lock` does for `std`'s.
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    ignore_poison(mutex.lock())
}

pub(crate) fn ignore_poison<T>(result: LockResult<T>) -> T {
    result.unwrap_or_else(|poisoned| poisoned.into_inner())
}
