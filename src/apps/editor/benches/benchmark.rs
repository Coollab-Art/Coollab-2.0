//! `cargo bench -p editor`: the editor's own costs, `editor::benchmarking::run_benchmark`.

/// Counts the heap, for each scenario's memory numbers. Here rather than in
/// the library, so the shipped editor keeps the system's allocator.
#[cfg(not(feature = "dhat-heap"))]
#[global_allocator]
static ALLOCATOR: benchmark::CountingAllocator = benchmark::CountingAllocator::new();

/// With `dhat-heap`, dhat's allocator counts instead: the scenarios' own heap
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
    editor::benchmarking::run_benchmark(&ALLOCATOR)
}
