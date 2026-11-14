//! The `profiler.*` group: timing scopes recorded on demand - every frame,
//! executed op, task slice and compile phase, with their statistics per scope
//! and thread, and a trace. See `guidelines/profiling.md`.

pub(in crate::command) mod scope_timings;
pub(in crate::command) mod start_recording;
pub(in crate::command) mod stop_recording;

pub use scope_timings::ScopeTimings;
pub use start_recording::StartRecording;
pub use stop_recording::StopRecording;

use crate::command::Availability;
use benchmark::ScopeRecorder;
use utils::{OptionExt, Result};

/// Available only where the editor installed its scope recorder: not in a
/// test, which logs through a subscriber of its own.
fn require_recorder() -> Availability {
    match crate::logging::scope_recorder() {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: "this editor records no scopes (a test)".to_owned(),
        },
    }
}

/// The recorder, which `require_recorder` already vouched for.
fn recorder() -> Result<&'static ScopeRecorder> {
    crate::logging::scope_recorder()
        .internal_context("a profiler command ran without a scope recorder, which its availability refuses")
}
