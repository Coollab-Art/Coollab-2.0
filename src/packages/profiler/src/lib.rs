//! Measuring performance, shared by the apps that do: the editor (its
//! profiler) and the tests app.
//! See `guidelines/profiling.md`.

#![forbid(unsafe_code)]

mod scope_recorder;

pub use scope_recorder::*;
