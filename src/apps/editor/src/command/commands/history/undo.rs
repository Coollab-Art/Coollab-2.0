use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Step the document back one entry. Produces no edits of its own, so it is
/// never on the undo stack itself.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Undo;

impl Command for Undo {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let touched = ctx.undo()?;
        // The nodes it brought back or changed are not instantiated yet.
        ctx.document.reconcile_with_library(ctx.library)?;
        super::show_changed_nodes(ctx, touched);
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

impl StaticRisk for Undo {
    const RISK: Risk = Risk::NonDestructive;
}
