//! Benchmarking: the statistics that say whether two runs differ, the
//! results' format, the budgets checked against them, and what a run needs to
//! know about the machine (its memory, its power state). Dev-only: nothing
//! shipped links it (`guidelines/profiling.md`).

mod budgets;
mod counting_allocator;
mod power;
mod report;
mod statistics;

pub use budgets::*;
pub use counting_allocator::*;
pub use power::*;
pub use report::*;
pub use statistics::*;
