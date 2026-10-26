use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Step the document forward one undone entry.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Redo;

impl Command for Redo {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let touched = ctx.redo()?;
        // See `Undo`.
        ctx.document.reconcile_with_library(ctx.library)?;
        super::show_changed_nodes(ctx, touched);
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

impl StaticRisk for Redo {
    const RISK: Risk = Risk::NonDestructive;
}
