use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Close the image export dialog, keeping its settings for the next export.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Close;

impl Command for Close {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.image_export_dialog.close();
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Close the image export dialog".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Close {
    const RISK: Risk = Risk::NonDestructive;
}
