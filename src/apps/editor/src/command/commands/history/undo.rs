use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Step the document back one entry. Produces no edits of its own, so it is
/// never on the undo stack itself.
#[derive(Deserialize, JsonSchema)]
pub struct Undo;

impl Command for Undo {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.undo()?;
        // Redoing a wire into an input the shader has since lost would
        // recreate it; undo can do the same in reverse. Repair either way.
        ctx.document.reconcile_with_library(ctx.library);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.can_undo() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "nothing to undo".to_owned(),
            }
        }
    }

    fn display_name(&self) -> String {
        "Undo".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Undo {
    const MUTATES: Mutates = Mutates::EditorState;
}
