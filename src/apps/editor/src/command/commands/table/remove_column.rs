use super::{column_of, require_column};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId, TableAt};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Remove a column of a table, with its cells. Recompiles the table.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveColumn {
    pub scene: SceneId,
    /// The column's pin id.
    #[schemars(with = "String")]
    pub column: SlotId,
}

impl Command for RemoveColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let column = column_of(ctx.document, &TableAt::Scene(self.scene), &self.column)?.id;
        ctx.apply(Edit::RemoveColumn {
            scene: self.scene,
            column,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_column(ctx, &TableAt::Scene(self.scene), &self.column)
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
