use super::{report_json, require_recording, take_recording};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Ends the recording and answers its statistics, as
/// `profiler.read_scope_timings` does.
#[derive(Deserialize, JsonSchema)]
pub struct StopRecording;

impl Command for StopRecording {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(report_json(&take_recording(ctx)?.finish())?.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_recording(ctx)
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
