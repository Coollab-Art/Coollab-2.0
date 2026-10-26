use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::settings::describe;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The machine settings, each with its value and its default. They stay on this computer, even when the user's settings follow them elsewhere. Change one with
/// `machine_settings.set`.
#[derive(Deserialize, JsonSchema)]
pub struct List;

impl Command for List {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(describe(&ctx.settings.machine)?).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List the machine settings".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for List {
    const RISK: Risk = Risk::ReadOnly;
}
