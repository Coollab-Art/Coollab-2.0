use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Undo one entry, only while it is still the last one: while the history
/// holds `undo_count` entries, as it did right after it. What a notice's
/// "Undo" runs, so a click undoes what the notice told of, never an edit
/// made since.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoLast {
    pub undo_count: usize,
}

impl Command for UndoLast {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let changes = ctx.undo()?;
        super::show_changes(ctx, changes);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.undo_count() == self.undo_count && ctx.can_undo() {
            Availability::Available
        } else {
            Availability::unavailable(
                "something else was done since: undo it first, with Ctrl+Z, then this",
            )
        }
    }

    fn display_name(&self) -> String {
        "Undo".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UndoLast {
    const RISK: Risk = Risk::NonDestructive;
}
