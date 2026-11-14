//! Benchmarking: the statistics that say whether two runs differ, the
//! results' format, the budgets checked against them, and the heap a run
//! counts. Dev-only: nothing
//! shipped links it (`guidelines/profiling.md`).

mod budgets;
mod counting_allocator;
mod report;
mod statistics;

pub use budgets::*;
pub use counting_allocator::*;
pub use report::*;
pub use statistics::*;
