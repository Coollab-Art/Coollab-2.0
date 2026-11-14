//! Benchmarking, shared by the tests app's `cargo bench` and the editor's:
//! the statistics that say whether two runs differ, the results' format, and
//! the budgets checked against them. Dev-only: nothing shipped links it
//! (`guidelines/profiling.md`).

#![forbid(unsafe_code)]

mod statistics;

pub use statistics::*;
