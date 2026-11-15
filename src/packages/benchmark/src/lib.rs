//! Benchmarking: the statistics that say whether two runs differ, the
//! results' format, the budgets checked against them, and the allocator that
//! counts a run's heap. Dev-only: nothing shipped links it
//! (`guidelines/profiling.md`).

mod bench_outputs;
mod budgets;
mod counting_allocator;
mod report;
mod sampling;
mod scope_outputs;
mod statistics;

pub use bench_outputs::*;
pub use budgets::*;
pub use counting_allocator::*;
pub use report::*;
pub use sampling::*;
pub use scope_outputs::*;
pub use statistics::*;
