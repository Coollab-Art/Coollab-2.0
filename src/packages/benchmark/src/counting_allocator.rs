//! A global allocator that counts: the heap our code holds, its peak, and how
//! many allocations it made - what a benchmark reports per test, and what
//! says a steady frame allocates next to nothing. Never installed by a
//! shipped app.
#![expect(
    unsafe_code,
    reason = "a global allocator is an unsafe trait: this one forwards to the system's"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

thread_local! {
    /// Const-initialized, with nothing to drop: reading it never allocates,
    /// which an allocator must not.
    static ALLOCATIONS_ON_THIS_THREAD: Cell<u64> = const { Cell::new(0) };
}

/// `#[global_allocator] static ALLOCATOR: CountingAllocator = CountingAllocator::new();`
pub struct CountingAllocator {
    live_bytes: AtomicUsize,
    peak_bytes: AtomicUsize,
    allocations: AtomicU64,
}

/// What the allocator counted, at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapCounts {
    pub live_bytes: usize,
    /// The most held at once since the last [`CountingAllocator::reset_peak`].
    pub peak_bytes: usize,
    /// Allocations and reallocations.
    pub allocations: u64,
}

impl CountingAllocator {
    pub const fn new() -> Self {
        Self {
            live_bytes: AtomicUsize::new(0),
            peak_bytes: AtomicUsize::new(0),
            allocations: AtomicU64::new(0),
        }
    }

    pub fn counts(&self) -> HeapCounts {
        HeapCounts {
            live_bytes: self.live_bytes.load(Ordering::Relaxed),
            peak_bytes: self.peak_bytes.load(Ordering::Relaxed),
            allocations: self.allocations.load(Ordering::Relaxed),
        }
    }

    /// The allocations and reallocations this thread made, through whichever
    /// counting allocator is installed: what says a real-time thread (the
    /// audio callback) allocates nothing.
    pub fn allocations_on_this_thread() -> u64 {
        ALLOCATIONS_ON_THIS_THREAD.try_with(Cell::get).unwrap_or(0)
    }

    /// The peak starts again from what is held now, which it returns: the
    /// baseline to measure the peak from, as another thread may allocate
    /// meanwhile.
    pub fn reset_peak(&self) -> usize {
        let live = self.live_bytes.load(Ordering::Relaxed);
        self.peak_bytes.store(live, Ordering::Relaxed);
        live
    }

    fn record_allocation(&self, bytes: usize) {
        self.allocations.fetch_add(1, Ordering::Relaxed);
        // Gone while the thread tears down: nothing left to count for.
        let _ = ALLOCATIONS_ON_THIS_THREAD.try_with(|count| count.set(count.get() + 1));
        let live = self.live_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        // A load first: below the peak, which is most of the time, no
        // read-modify-write contends for the line.
        if live > self.peak_bytes.load(Ordering::Relaxed) {
            self.peak_bytes.fetch_max(live, Ordering::Relaxed);
        }
    }

    fn record_deallocation(&self, bytes: usize) {
        self.live_bytes.fetch_sub(bytes, Ordering::Relaxed);
    }
}

impl Default for CountingAllocator {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: every call forwards to `System` with the caller's own arguments,
// which uphold `GlobalAlloc`'s contract; the counting touches atomics only and
// never allocates.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            self.record_allocation(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc_zeroed` requires.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            self.record_allocation(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: a pointer this allocator gave, with its layout.
        unsafe { System.dealloc(pointer, layout) };
        self.record_deallocation(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: a pointer this allocator gave, its layout, and a new size
        // the caller vouches for, as `GlobalAlloc::realloc` requires.
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            self.record_deallocation(layout.size());
            self.record_allocation(new_size);
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_live_bytes_peak_and_allocations_through_a_realloc() {
        let allocator = CountingAllocator::new();
        let small = Layout::from_size_align(100, 8).unwrap();
        // SAFETY: each pointer is freed once, with the layout it has.
        unsafe {
            let first = allocator.alloc(small);
            let second = allocator.alloc_zeroed(small);
            allocator.dealloc(first, small);
            let grown = allocator.realloc(second, small, 300);
            assert_eq!(
                allocator.counts(),
                HeapCounts {
                    live_bytes: 300,
                    peak_bytes: 300,
                    allocations: 3
                }
            );
            allocator.dealloc(grown, Layout::from_size_align(300, 8).unwrap());
        }
        allocator.reset_peak();
        assert_eq!(allocator.counts().peak_bytes, 0);
    }
}
