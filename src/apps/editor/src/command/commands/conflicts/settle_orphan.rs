use super::{require_unsettled, session, unsettled};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Conflict, OrphanSettlement};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Settle a clip of a Switcher left in no cell, its layer or its column removed by another
/// session: move it to a free cell of its layer - of the top layer when its own is gone - or a new
/// column when the row is full, or remove it. One undo step.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettleOrphan {
    /// As `conflicts.list` names it.
    pub id: u64,
    pub settlement: OrphanSettlement,
}

impl Command for SettleOrphan {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let Some(Conflict::Orphan(conflict)) = unsettled(ctx).and_then(|all| all.get(&self.id))
        else {
            return Err(internal_error!(
                "settling conflict {} as an orphaned clip, which it is not",
                self.id
            ));
        };
        let conflict = conflict.clone();
        let edits =
            ctx.document
                .orphan_settlement_edits(&conflict, self.settlement, ctx.node_ids)?;
        session(ctx)?.settle_conflict(self.id);
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let is_an_orphan = unsettled(ctx)
            .and_then(|conflicts| conflicts.get(&self.id))
            .is_none_or(|conflict| matches!(conflict, Conflict::Orphan(_)));
        if !is_an_orphan {
            return Availability::unavailable("this conflict is on no orphaned clip");
        }
        require_unsettled(ctx, self.id)
    }

    fn display_name(&self) -> String {
        match self.settlement {
            OrphanSettlement::Move => "Move the clip to a free cell",
            OrphanSettlement::Remove => "Remove the clip",
        }
        .to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SettleOrphan {
    const RISK: Risk = Risk::Undoable;
}
