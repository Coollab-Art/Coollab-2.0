use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt};

/// What the preview's runtime counted since the editor launched: each counter
/// (ops executed, uploads, copies, etc.) with the op kinds that did it. Read
/// twice around a change to see what it cost.
#[derive(Deserialize, JsonSchema)]
pub struct ReadCounters;

impl Command for ReadCounters {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let json = serde_json::to_value(ctx.preview.counter_snapshot())
            .internal_context("the counters do not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Read what the runtime counted since launch".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadCounters {
    const RISK: Risk = Risk::ReadOnly;
}
