use super::{edit_columns, require_column};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Remove a column of a table, with its cells. Recompiles the table.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveColumn {
    pub scene: SceneId,
    /// The column's id.
    #[schemars(with = "String")]
    pub column: SlotId,
}

impl Command for RemoveColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_columns(ctx, self.scene, |columns, cells| {
            cells.remove_column(&self.column)?;
            columns.retain(|column| column.id != self.column);
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_column(ctx, self.scene, &self.column)
    }

    fn display_name(&self) -> String {
        format!("Remove the column {}", self.column)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RemoveColumn {
    const RISK: Risk = Risk::Undoable;
}
