use super::{report_json, take_recording};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use derivative::Derivative;
use profiler::{Recording, Trace};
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
        let handle = ctx.tasks.spawn(WriteTrace {
            path: self.trace_out,
            recording: take_recording(ctx)?,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match &ctx.scope_recordings.command_recording {
            None => Availability::Unavailable {
                reason: "no recording under way: start one with `profiler.start_recording { with_trace: true }`".to_owned(),
            },
            Some(recording) if recording.trace() == Trace::Skip => Availability::Unavailable {
                reason: "this recording keeps no trace: start the next one `with_trace`, or end this one with `profiler.stop_recording`".to_owned(),
            },
            Some(_) => Availability::Available,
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

/// Ends the recording, and builds and writes its trace, off the UI thread:
/// it can be tens of megabytes. The recording ends when the task runs, a
/// moment after the command.
#[derive(Derivative)]
#[derivative(Debug)]
struct WriteTrace {
    path: PathBuf,
    #[derivative(Debug = "ignore")]
    recording: Recording,
}

impl Task for WriteTrace {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Write the timing trace".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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
        let report = self.recording.finish();
        let trace = report
            .chrome_trace()
            .internal_context("a recording started with a trace finished without one")?;
        crate::files::write_file(&self.path, trace.as_bytes())
            .with_context(|| format!("writing the timing trace to {}", self.path.display()))?;
        report_json(&report)
    }
}
