use super::{recorder, require_recorder};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Result, ResultExt, user_error};

/// Ends the recording and answers its statistics, as `profiler.scope_timings`
/// does. With `trace_out`, also writes its trace there, in the Chrome trace
/// format that ui.perfetto.dev opens: the recording must have been started
/// `with_trace`.
#[derive(Deserialize, JsonSchema)]
pub struct StopRecording {
    /// Where to write the trace, a `.json` file; replaced if it exists.
    #[serde(default)]
    pub trace_out: Option<PathBuf>,
}

impl Command for StopRecording {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let report = recorder()?.stop().ok_or_else(|| {
            user_error!("no recording under way")
                .fix("start one with `profiler.start_recording`")
        })?;
        let statistics =
            serde_json::to_value(&report).internal_context("a scope report does not serialize")?;
        let Some(path) = self.trace_out else {
            return Ok(CommandOutput::Json(statistics).into());
        };
        let trace = report.chrome_trace().ok_or_else(|| {
            user_error!("this recording kept no trace")
                .fix("start the next one with `with_trace`")
        })?;
        let handle = ctx.tasks.spawn(WriteTrace {
            path,
            trace,
            statistics,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        require_recorder()
    }

    fn display_name(&self) -> String {
        "Stop recording timing scopes".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StopRecording {
    // It may replace the file at `trace_out`.
    const RISK: Risk = Risk::Destructive;
}

/// Writes the trace off the UI thread: it can be tens of megabytes.
struct WriteTrace {
    path: PathBuf,
    trace: String,
    statistics: Value,
}

impl std::fmt::Debug for WriteTrace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "WriteTrace {{ path: {:?} }}", self.path)
    }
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
        #[cfg(not(target_arch = "wasm32"))]
        {
            utils::create_parent_folder(&self.path)?;
            utils::write_atomically(&self.path, self.trace.as_bytes())
                .with_context(|| format!("writing the timing trace to {}", self.path.display()))?;
            Ok(CommandOutput::Json(self.statistics))
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(utils::desktop_only!("Writing a file by its path"))
        }
    }
}
