//! The primitives the scheduler's thread handshakes are built on - the lane
//! queue's lock and condvar, the record's state and cancelled flags - taken
//! from `loom` when compiled with `--cfg loom`, so `loom_tests` can explore
//! every interleaving of them. Everything else in the crate keeps `std`.

#[cfg(not(loom))]
pub(crate) use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(not(loom))]
pub(crate) use std::sync::{Mutex, MutexGuard};
// A browser has no worker to sleep on one.
#[cfg(all(not(loom), not(target_arch = "wasm32")))]
pub(crate) use std::sync::Condvar;

#[cfg(loom)]
pub(crate) use loom::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(loom)]
pub(crate) use loom::sync::{Condvar, Mutex, MutexGuard};

use std::sync::LockResult;

/// `AtomicU64::try_update`, which `std` renamed from `fetch_update` (now
/// deprecated) and `loom` still calls `fetch_update`.
pub(crate) fn try_update(
    atomic: &AtomicU64,
    set_order: Ordering,
    fetch_order: Ordering,
    update: impl FnMut(u64) -> Option<u64>,
) -> Result<u64, u64> {
    #[cfg(not(loom))]
    return atomic.try_update(set_order, fetch_order, update);
    #[cfg(loom)]
    return atomic.fetch_update(set_order, fetch_order, update);
}

/// `mutex.lock()` with poisoning ignored, as `utils::lock` does for `std`'s.
// `loom`'s mutex is not `std`'s, which alone the lint refuses.
#[cfg_attr(
    not(loom),
    expect(
        clippy::disallowed_methods,
        reason = "the crate's one place a mutex is locked"
    )
)]
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    ignore_poison(mutex.lock())
}

pub(crate) fn ignore_poison<T>(result: LockResult<T>) -> T {
    result.unwrap_or_else(|poisoned| poisoned.into_inner())
}
