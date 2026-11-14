use super::read_scope_timings::internal_error_refused;
use super::recording_availability;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt};

/// Ends the recording and answers its statistics, as
/// `profiler.read_scope_timings` does.
#[derive(Deserialize, JsonSchema)]
pub struct StopRecording;

impl Command for StopRecording {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let report = ctx
            .profiler
            .command_recording
            .take()
            .ok_or_else(|| internal_error_refused("no recording under way".to_owned()))?
            .finish();
        let json = serde_json::to_value(report).internal_context("a scope report does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        recording_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Stop recording timing scopes".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StopRecording {
    // What it measured is in its answer.
    const RISK: Risk = Risk::NonDestructive;
}
