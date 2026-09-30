use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Open the command palette, with an empty search. View state only.
#[derive(Deserialize, JsonSchema)]
pub struct Open;

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.palette.open();
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Open the command palette".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Open {
    const MUTATES: Mutates = Mutates::EditorState;
}
