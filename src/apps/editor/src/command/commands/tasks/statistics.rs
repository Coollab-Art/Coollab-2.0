use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt};

/// What the background tasks of each kind that ended took, the kinds that
/// kept the workers busiest first: how many, how many were cancelled or
/// failed, and the median, 95th percentile and max of how long they waited
/// for a lane (high: the lane is saturated), took from spawn to end, and
/// were busy. What `tasks.list` can't say once a task is gone.
#[derive(Deserialize, JsonSchema)]
pub struct Statistics;

impl Command for Statistics {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let json = serde_json::to_value(ctx.tasks.statistics())
            .internal_context("the tasks' statistics do not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Show what each kind of background task took".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Statistics {
    const RISK: Risk = Risk::ReadOnly;
}
