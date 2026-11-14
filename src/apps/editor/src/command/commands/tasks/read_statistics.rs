use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt};

/// What the background tasks of each kind that ended took, the kinds with
/// the most busy time first: how many, how many were cancelled or failed,
/// how many slices they started, and the median, 95th percentile and max of
/// how long they waited for a lane (high: the lane is saturated), and - of
/// those done - their spawn to end, busy time and longest poll (high: it held
/// its thread), in milliseconds. A runtime job reports its failures to the
/// runtime, not as a failed task. What `tasks.list` can't say once a task is
/// gone.
#[derive(Deserialize, JsonSchema)]
pub struct ReadStatistics;

impl Command for ReadStatistics {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let json = serde_json::to_value(ctx.tasks.statistics())
            .internal_context("the tasks' statistics do not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Read the timing statistics of each kind of background task".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadStatistics {
    const RISK: Risk = Risk::ReadOnly;
}
