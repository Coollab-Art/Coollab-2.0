use super::{require_unsettled, session, unsettled};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{CellSettlement, Conflict};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Settle a cell of a Switcher both sessions filled: move the clip it hides to the nearest free
/// cell of its layer - or a new column, when the row is full - or remove one of the two clips.
/// One undo step. `conflicts.keep` keeps both in the cell.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettleCell {
    /// As `conflicts.list` names it.
    pub id: u64,
    pub settlement: CellSettlement,
}

impl Command for SettleCell {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let Some(Conflict::Cell(conflict)) = unsettled(ctx).and_then(|all| all.get(&self.id))
        else {
            return Err(internal_error!(
                "settling conflict {} as a cell, which it is not",
                self.id
            ));
        };
        let conflict = conflict.clone();
        let edits = ctx
            .document
            .cell_settlement_edits(&conflict, self.settlement, ctx.node_ids)?;
        session(ctx)?.settle_conflict(self.id);
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let is_a_cell = unsettled(ctx)
            .and_then(|conflicts| conflicts.get(&self.id))
            .is_none_or(|conflict| matches!(conflict, Conflict::Cell(_)));
        if !is_a_cell {
            return Availability::unavailable("this conflict is on a field, not a cell");
        }
        require_unsettled(ctx, self.id)
    }

    fn display_name(&self) -> String {
        match self.settlement {
            CellSettlement::Move => "Move the hidden clip to a free cell",
            CellSettlement::RemoveShown => "Remove the clip shown",
            CellSettlement::RemoveHidden => "Remove the hidden clip",
        }
        .to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SettleCell {
    const RISK: Risk = Risk::Undoable;
}
