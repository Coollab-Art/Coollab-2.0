use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{OptionExt, Result};

/// Opens the last performance report recorded, as the JSON a bug report
/// would send, in the app the system opens JSON with: to read it before
/// sending it.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenPerformanceReport;

impl Command for OpenPerformanceReport {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let bundle = ctx
            .feedback
            .performance_bundle
            .clone()
            .internal_context("no performance report recorded, which availability refuses")?;
        let handle = ctx.tasks.spawn(OpenReport {
            json: bundle.json.clone(),
            file: std::env::temp_dir().join("coollab-performance-report.json"),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.feedback.performance_bundle {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "no performance report recorded: Help > Record a performance report"
                    .to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        "Open the performance report".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for OpenPerformanceReport {
    // It replaces the file it writes, in the temporary folder.
    const RISK: Risk = Risk::NonDestructive;
}

/// Writes the report to a file and opens it, off the UI thread.
#[derive(derivative::Derivative)]
#[derivative(Debug)]
struct OpenReport {
    #[derivative(Debug = "ignore")]
    json: String,
    file: PathBuf,
}

impl Task for OpenReport {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Open the performance report".to_owned()
    }

    fn family(&self) -> Family {
        Family::Visible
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
            use utils::ResultExt;
            utils::write_atomically(&self.file, self.json.as_bytes())?;
            opener::open(&self.file)
                .with_context(|| format!("could not open '{}'", self.file.display()))
                .fix("open the file yourself")?;
            Ok(CommandOutput::Nothing)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(utils::desktop_only!("Opening a file"))
        }
    }
}
