use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Step the document forward one undone entry.
#[derive(Deserialize, JsonSchema)]
pub struct Redo;

impl Command for Redo {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.redo()?;
        // See `Undo`.
        ctx.document.reconcile_with_library(ctx.library);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.can_redo() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "nothing to redo".to_owned(),
            }
        }
    }

    fn display_name(&self) -> String {
        "Redo".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Redo {
    const MUTATES: Mutates = Mutates::EditorState;
}
