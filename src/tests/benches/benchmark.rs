//! `cargo bench -p tests`: every test timed, `tests::run_benchmark`.

/// Counts the heap, for the benchmark's memory numbers. Here rather than in
/// the library, so the snapshot suite keeps the system's allocator.
#[global_allocator]
static ALLOCATOR: benchmark::CountingAllocator = benchmark::CountingAllocator::new();

fn main() -> std::process::ExitCode {
    tests::run_benchmark(&ALLOCATOR)
}
