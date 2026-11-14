use super::{recording, report_json, require_recording};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The statistics of the recording under way, per scope and thread: count,
/// total, median, 95th percentile and max, in milliseconds, the scopes that
/// took the most time first. A scope's time includes the scopes nested in
/// it.
#[derive(Deserialize, JsonSchema)]
pub struct ReadScopeTimings;

impl Command for ReadScopeTimings {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(report_json(&recording(ctx)?.snapshot())?.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_recording(ctx)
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
