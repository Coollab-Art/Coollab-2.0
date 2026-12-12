use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Stop waiting for a control to map, and leave Learn mode.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopLearning;

impl Command for StopLearning {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.learning = None;
        ctx.controllers.learn_mode = false;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.controllers.learning.is_none() && !ctx.controllers.learn_mode {
            return Availability::nothing_to_do("no control is being learned");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Stop mapping controllers".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StopLearning {
    const RISK: Risk = Risk::NonDestructive;
}
