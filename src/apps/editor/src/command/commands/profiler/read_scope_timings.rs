use super::{recording, recording_availability};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt, internal_error};

/// The statistics of the recording under way, per scope and thread: count,
/// total, median, 95th percentile and max, in milliseconds, the scopes that
/// took the most time first. A scope's time includes the scopes nested in
/// it.
#[derive(Deserialize, JsonSchema)]
pub struct ReadScopeTimings;

impl Command for ReadScopeTimings {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let report = recording(ctx).map_err(internal_error_refused)?.snapshot();
        let json = serde_json::to_value(report).internal_context("a scope report does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        recording_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Read the timing scopes recorded so far".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadScopeTimings {
    const RISK: Risk = Risk::ReadOnly;
}

/// What its availability refused, reached anyway: a bug.
pub(super) fn internal_error_refused(reason: String) -> utils::Error {
    internal_error!("a profiler command ran although unavailable: {reason}")
}
