use std::sync::{LockResult, Mutex, MutexGuard};

/// The value of a lock result, poisoned or not. A poisoned lock only means
/// another thread panicked while holding it; its data is still readable, and
/// refusing it would take down the thread that asks.
pub fn ignore_poison<T>(result: LockResult<T>) -> T {
    result.unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `mutex.lock()` with poisoning ignored - see [`ignore_poison`].
#[expect(
    clippy::disallowed_methods,
    reason = "the one place a std mutex is locked"
)]
pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    ignore_poison(mutex.lock())
}
