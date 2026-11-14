//! The `runtime.*` group: what the preview's runtime did and holds - its
//! counters since launch, its GPU objects, its cache store, the process's
//! memory. See `guidelines/profiling.md`.

pub(in crate::command) mod read_counters;
pub(in crate::command) mod read_resources;

pub use read_counters::ReadCounters;
pub use read_resources::ReadResources;
