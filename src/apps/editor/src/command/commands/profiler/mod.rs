//! The `profiler.*` group: timing scopes recorded on demand - every frame,
//! executed op, task slice and compile phase - with their statistics per
//! scope and thread, and a trace. One recording at a time, the commands'
//! own, which the `profiler.scope_timings` window's never ends. See
//! `guidelines/profiling.md`.

pub(in crate::command) mod read_frame_times;
pub(in crate::command) mod read_preview_costs;
pub(in crate::command) mod read_scope_timings;
pub(in crate::command) mod start_performance_report;
pub(in crate::command) mod start_recording;
pub(in crate::command) mod stop_performance_report;
pub(in crate::command) mod stop_recording;
pub(in crate::command) mod stop_recording_and_write_trace;

pub use read_frame_times::ReadFrameTimes;
pub use read_preview_costs::ReadPreviewCosts;
pub use read_scope_timings::ReadScopeTimings;
pub use start_performance_report::StartPerformanceReport;
pub use start_recording::StartRecording;
pub use stop_performance_report::StopPerformanceReport;
pub use stop_recording::StopRecording;
pub use stop_recording_and_write_trace::StopRecordingAndWriteTrace;

use crate::command::{Availability, CommandContext, CommandOutput};
use profiler::{Recording, ScopeReport};
use utils::{OptionExt, Result, ResultExt};

/// Available while the commands' recording is under way.
fn require_recording(ctx: &CommandContext) -> Availability {
    match ctx.scope_recordings.command_recording {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: "no recording under way: start one with `profiler.start_recording`".to_owned(),
        },
    }
}

fn recording<'a>(ctx: &'a CommandContext) -> Result<&'a Recording> {
    ctx.scope_recordings
        .command_recording
        .as_ref()
        .internal_context("no recording under way, which the command's availability refuses")
}

fn take_recording(ctx: &mut CommandContext) -> Result<Recording> {
    ctx.scope_recordings
        .command_recording
        .take()
        .internal_context("no recording under way, which the command's availability refuses")
}

fn report_json(report: &ScopeReport) -> Result<CommandOutput> {
    let json =
        serde_json::to_value(report).internal_context("a scope report does not serialize")?;
    Ok(CommandOutput::Json(json))
}
