//! Measuring performance, shared by the apps that do: the editor (its
//! profiler and the performance report) and the tests app (its benchmarks).
//! See `guidelines/profiling.md`.

#![forbid(unsafe_code)]

mod scope_recorder;

pub use scope_recorder::*;
