use super::{recorder, require_recorder};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt, user_error};

/// The statistics of the recording under way, per scope and thread: count,
/// total, median, 95th percentile and max, in milliseconds, the scopes that
/// took the most time first. A scope's time includes the scopes nested in
/// it.
#[derive(Deserialize, JsonSchema)]
pub struct ScopeTimings;

impl Command for ScopeTimings {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let report = recorder()?.snapshot().ok_or_else(|| {
            user_error!("no recording under way")
                .fix("start one with `profiler.start_recording`")
        })?;
        let json = serde_json::to_value(report).internal_context("a scope report does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        require_recorder()
    }

    fn display_name(&self) -> String {
        "Read the timing scopes recorded so far".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ScopeTimings {
    const RISK: Risk = Risk::ReadOnly;
}
