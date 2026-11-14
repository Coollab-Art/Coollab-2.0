use super::read_scope_timings::internal_error_refused;
use super::recording;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use benchmark::{ScopeReport, Trace};
use derivative::Derivative;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{OptionExt, Result, ResultExt};

/// Ends a recording started `with_trace`, answers its statistics as
/// `profiler.stop_recording` does, and writes its trace to `trace_out`, in
/// the Chrome trace format that ui.perfetto.dev opens.
#[derive(Deserialize, JsonSchema)]
pub struct StopRecordingAndWriteTrace {
    /// Where to write the trace, a `.json` file; replaced if it exists.
    pub trace_out: PathBuf,
}

impl Command for StopRecordingAndWriteTrace {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let report = ctx
            .profiler
            .command_recording
            .take()
            .ok_or_else(|| internal_error_refused("no recording under way".to_owned()))?
            .finish();
        let handle = ctx.tasks.spawn(WriteTrace {
            path: self.trace_out,
            report,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match recording(ctx) {
            Err(reason) => Availability::Unavailable { reason },
            Ok(recording) if recording.trace() == Trace::Skip => Availability::Unavailable {
                reason: "this recording keeps no trace: start the next one `with_trace`, or end this one with `profiler.stop_recording`".to_owned(),
            },
            Ok(_) => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Stop recording timing scopes, and write the trace".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StopRecordingAndWriteTrace {
    // It replaces the file at `trace_out`.
    const RISK: Risk = Risk::Destructive;
}

/// Builds and writes the trace off the UI thread: it can be tens of
/// megabytes.
#[derive(Derivative)]
#[derivative(Debug)]
struct WriteTrace {
    path: PathBuf,
    #[derivative(Debug = "ignore")]
    report: ScopeReport,
}

impl Task for WriteTrace {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Write the timing trace".to_owned()
    }

    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        let trace = self
            .report
            .chrome_trace()
            .internal_context("a recording started with a trace finished without one")?;
        crate::files::write_file(&self.path, trace.as_bytes())
            .with_context(|| format!("writing the timing trace to {}", self.path.display()))?;
        let statistics =
            serde_json::to_value(&self.report).internal_context("a scope report does not serialize")?;
        Ok(CommandOutput::Json(statistics))
    }
}
