//! A global allocator that counts: the heap our code holds, its peak, and how
//! many allocations it made - what a benchmark reports per test, and what
//! says a steady frame allocates next to nothing. Installed by the tests app
//! and the editor's bench only, never by the shipped editor.
#![expect(
    unsafe_code,
    reason = "a global allocator is an unsafe trait: this one forwards to the system's"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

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

    /// The peak starts again from what is held now.
    pub fn reset_peak(&self) {
        self.peak_bytes
            .store(self.live_bytes.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    fn grew(&self, bytes: usize) {
        self.allocations.fetch_add(1, Ordering::Relaxed);
        let live = self.live_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak_bytes.fetch_max(live, Ordering::Relaxed);
    }

    fn shrank(&self, bytes: usize) {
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
            self.grew(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc_zeroed` requires.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            self.grew(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: a pointer this allocator gave, with its layout.
        unsafe { System.dealloc(pointer, layout) };
        self.shrank(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: a pointer this allocator gave, its layout, and a new size
        // the caller vouches for, as `GlobalAlloc::realloc` requires.
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            self.shrank(layout.size());
            self.grew(new_size);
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
                HeapCounts { live_bytes: 300, peak_bytes: 300, allocations: 3 }
            );
            allocator.dealloc(grown, Layout::from_size_align(300, 8).unwrap());
        }
        allocator.reset_peak();
        assert_eq!(allocator.counts().peak_bytes, 0);
    }
}
