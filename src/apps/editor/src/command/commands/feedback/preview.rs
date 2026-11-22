use super::{draft_availability, report_parts};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::feedback::{Draft, ReportParts};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// What `feedback.send` would send for the same arguments, sending nothing:
/// to show the user before asking whether to send it. The log, often long,
/// comes as its size, its file and its last lines, the project and the
/// performance report as their size; the rest as is.
#[derive(Deserialize, JsonSchema)]
pub struct Preview {
    #[serde(flatten)]
    pub draft: Draft,
}

impl Command for Preview {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let parts = report_parts(ctx, self.draft)?;
        let handle = ctx.tasks.spawn(PreviewReport { parts })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        draft_availability(ctx, &self.draft)
    }

    fn display_name(&self) -> String {
        "Preview a report".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Preview {
    const RISK: Risk = Risk::ReadOnly;
}

/// Reads the log off the UI thread.
#[derive(Debug)]
struct PreviewReport {
    parts: ReportParts,
}

impl Task for PreviewReport {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Preview a report".to_owned()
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
        WhenUnwanted::Cancel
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
        /// How much of the log's end the preview shows.
        const LAST_LINES: usize = 40;
        let file = self.parts.log.clone();
        let report = self.parts.assemble()?;
        let log = report.log.as_ref().map(|log| {
            let lines: Vec<&str> = log.lines().collect();
            json!({
                "file": file.as_ref().map(|file| file.display().to_string()),
                "bytes": log.len(),
                "last_lines": lines[lines.len().saturating_sub(LAST_LINES)..].join("\n"),
            })
        });
        Ok(CommandOutput::Json(json!({
            "kind": report.kind,
            "message": report.message,
            "email": report.email,
            "version": report.version,
            "about": report.about,
            "log": log,
            "project": report.project.as_ref().map(|files| json!({
                "bytes": files.iter().map(|(_, bytes)| bytes.len()).sum::<usize>(),
            })),
            "performance": report.performance_bundle.as_ref().map(|bundle| json!({
                "recording_started_at": bundle.recording_started_at,
                "bytes": bundle.json.len(),
            })),
        })))
    }
}
