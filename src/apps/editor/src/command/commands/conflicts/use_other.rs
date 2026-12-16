use super::{require_unsettled, session, unsettled};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Conflict;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result, internal_error};

/// Settle a conflict with the value the document did not keep: the other
/// session's, or this one's. One undo step. A field no edit sets - shown as
/// "another change" - can only be kept.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseOther {
    /// As `conflicts.list` names it.
    pub id: u64,
}

// TODO(Multi-User) undoing "use mine" over a teammate's kept value leaves
// mine: Loro's undo restores the value this session had before, its own
// earlier one, not the teammate's it replaced. Undo should restore what the
// field held just before the undone entry when another session wrote it,
// which needs the version before each history entry (`command::History`).
impl Command for UseOther {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let conflict = session(ctx)?
            .settle_conflict(self.id)
            .with_internal_context(|| format!("settling conflict {}, which is settled", self.id))?;
        let Conflict::Field(conflict) = conflict else {
            return Err(internal_error!(
                "using the other version of conflict {}, which is on no field",
                self.id
            ));
        };
        let edit = conflict
            .use_other
            .with_internal_context(|| format!("conflict {} is on a field no edit sets", self.id))?;
        ctx.apply(edit)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if unsettled(ctx)
            .and_then(|conflicts| conflicts.get(&self.id))
            .is_some_and(|conflict| match conflict {
                Conflict::Field(conflict) => conflict.use_other.is_none(),
                Conflict::Cell(_) | Conflict::Orphan(_) => true,
            })
        {
            return Availability::unavailable(
                "this change can only be kept, or settled with conflicts.settle_cell for a cell, conflicts.settle_orphan for a clip in no cell",
            );
        }
        require_unsettled(ctx, self.id)
    }

    fn display_name(&self) -> String {
        "Use the other version".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UseOther {
    const RISK: Risk = Risk::Undoable;
}
