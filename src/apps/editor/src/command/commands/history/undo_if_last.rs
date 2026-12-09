use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, EntryStamp,
    Risk, StampedEntry, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Undo the last entry, only while it is the one `entry` stamped: never an
/// edit made since.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoIfLast {
    pub entry: EntryStamp,
}

impl Command for UndoIfLast {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let changes = ctx.undo()?;
        super::show_changes(ctx, changes);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.entry.compare_with(ctx.last_history_entry()) {
            StampedEntry::Last => Availability::Available,
            StampedEntry::Undone => Availability::nothing_to_do("already undone"),
            StampedEntry::Buried => Availability::unavailable(
                "something else was done since: undo that first, then this",
            ),
        }
    }

    fn display_name(&self) -> String {
        "Undo".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UndoIfLast {
    const RISK: Risk = Risk::NonDestructive;
}
