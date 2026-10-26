use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::settings::describe;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The user settings, each with its value and its default. They follow the person to every machine they use Coollab on. Change one with
/// `user_settings.set`.
#[derive(Deserialize, JsonSchema)]
pub struct List;

impl Command for List {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(describe(&ctx.settings.user)?).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List the user settings".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for List {
    const RISK: Risk = Risk::ReadOnly;
}
