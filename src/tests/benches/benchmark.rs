//! `cargo bench -p tests`: every test timed, `tests::run_benchmark`.

/// Counts the heap, for the benchmark's memory numbers. Here rather than in
/// the library, so the snapshot suite keeps the system's allocator.
#[cfg(not(feature = "dhat-heap"))]
#[global_allocator]
static ALLOCATOR: benchmark::CountingAllocator = benchmark::CountingAllocator::new();

/// With `dhat-heap`, dhat's allocator counts instead: the tests' own heap
/// numbers read zero.
#[cfg(feature = "dhat-heap")]
#[global_allocator]
static DHAT: dhat::Alloc = dhat::Alloc;
#[cfg(feature = "dhat-heap")]
static ALLOCATOR: benchmark::CountingAllocator = benchmark::CountingAllocator::new();

fn main() -> std::process::ExitCode {
    // Writes `dhat-heap.json` when dropped, at the end of the run.
    #[cfg(feature = "dhat-heap")]
    let _profiler = dhat::Profiler::new_heap();
    tests::run_benchmark(&ALLOCATOR)
}
