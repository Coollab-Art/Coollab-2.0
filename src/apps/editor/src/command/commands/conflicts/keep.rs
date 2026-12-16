use super::{require_unsettled, session, unsettled};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Conflict;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Settle a conflict with the value the document kept - for a cell of a
/// Switcher, with both its clips in it: it is no longer offered. Changes
/// nothing in the project. Not a clip in no cell, which would show nowhere.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Keep {
    /// As `conflicts.list` names it.
    pub id: u64,
}

impl Command for Keep {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        session(ctx)?.settle_conflict(self.id);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let conflict = unsettled(ctx).and_then(|conflicts| conflicts.get(&self.id));
        if matches!(conflict, Some(Conflict::Orphan(_))) {
            return Availability::unavailable(
                "a clip in no cell shows nowhere: move it or remove it (conflicts.settle_orphan)",
            );
        }
        require_unsettled(ctx, self.id)
    }

    fn display_name(&self) -> String {
        "Keep this version".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Keep {
    const RISK: Risk = Risk::NonDestructive;
}
