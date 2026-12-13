use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Turn Learn mode on or off, for mapping many values in a row: while it is
/// on, every value a control can drive - in the Inspector, and the playback
/// bar's speed, play and reset - shows the controls mapped to it, and a click
/// on one selects it instead of editing it; the next control moved maps onto
/// the selected value, and the selection clears.
#[derive(Hash, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLearnMode {
    pub on: bool,
}

impl Command for SetLearnMode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.learn_mode = self.on;
        ctx.controllers.learning = None;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.controllers.learn_mode == self.on {
            return Availability::nothing_to_do(if self.on {
                "Learn mode is already on"
            } else {
                "Learn mode is already off"
            });
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        let state = if self.on { "on" } else { "off" };
        format!("Turn the controllers' Learn mode {state}")
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetLearnMode {
    const RISK: Risk = Risk::NonDestructive;
}
