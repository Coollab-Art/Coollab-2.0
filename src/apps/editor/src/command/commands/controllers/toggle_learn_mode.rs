use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Turn Learn mode on or off, for mapping many values in a row: while it is
/// on, every value a control can drive in the Inspector shows the controls
/// mapped to it, and a click on one selects it instead of editing it; the next
/// control moved maps onto the selected value, and the selection clears.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToggleLearnMode;

impl Command for ToggleLearnMode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let controllers = &mut ctx.controllers;
        controllers.learn_mode = !controllers.learn_mode;
        controllers.learning = None;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Toggle the controllers' Learn mode".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ToggleLearnMode {
    const RISK: Risk = Risk::NonDestructive;
}
