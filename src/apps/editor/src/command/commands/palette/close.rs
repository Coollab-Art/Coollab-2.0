use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

// Open and close rather than a toggle: `185-Debug Options.md`.
/// Close the command palette. Nothing happens if it is already closed. View
/// state only.
#[derive(Deserialize, JsonSchema)]
pub struct Close;

impl Command for Close {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.palette.close();
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Close the command palette".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Close {
    const MUTATES: Mutates = Mutates::EditorState;
}
