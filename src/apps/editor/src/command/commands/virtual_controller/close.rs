use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Close the virtual controller's window.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Close;

impl Command for Close {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.virtual_controller_open = false;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if !ctx.controllers.virtual_controller_open {
            return Availability::nothing_to_do("The virtual controller is already closed");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Close the virtual controller".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Close {
    const RISK: Risk = Risk::NonDestructive;
}
