use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Open the virtual controller: 8 sliders and 8 buttons standing in for a
/// controller, to try mappings without one.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Open;

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.virtual_controller_open = true;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.controllers.virtual_controller_open {
            return Availability::nothing_to_do("The virtual controller is already open");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Open the virtual controller".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Open {
    const RISK: Risk = Risk::NonDestructive;
}
