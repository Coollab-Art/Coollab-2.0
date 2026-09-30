use crate::command::{
    Availability, Coalesce, Command, CommandContext, CommandOutput, Mutates, StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Open the command palette, or close it if it is open. View state only.
#[derive(Deserialize, JsonSchema)]
pub struct Toggle;

impl Command for Toggle {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        ctx.palette.toggle();
        Ok(CommandOutput::Nothing)
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Command palette".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Toggle {
    const MUTATES: Mutates = Mutates::EditorState;
}
