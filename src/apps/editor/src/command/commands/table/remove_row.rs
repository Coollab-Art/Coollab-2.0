use super::{edit_rows, require_row};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove a row of a table, from 0. Rewrites the rows' file, which the
/// table reads again with no recompile.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRow {
    pub scene: SceneId,
    pub row: usize,
}

impl Command for RemoveRow {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_rows(ctx, self.scene, |cells, _| cells.remove_row(self.row))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_row(ctx, self.scene, self.row)
    }

    fn display_name(&self) -> String {
        format!("Remove row {}", self.row)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RemoveRow {
    const RISK: Risk = Risk::Undoable;
}
