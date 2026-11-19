use super::{edit_columns, require_column_id_free, require_column_kind};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{SlotId, TypeKind};
use table::ColumnDeclaration;
use utils::Result;

/// Add a column to a table, last, each of its cells at the column's start -
/// 0 for a number. Recompiles the table.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddColumn {
    pub scene: SceneId,
    /// The column's id, which its header in the CSV is.
    #[schemars(with = "String")]
    pub column: SlotId,
    /// One of `table::COLUMN_KINDS`: `"Number"`, `"Integer"` or `"Text"`.
    #[schemars(with = "String")]
    pub kind: TypeKind,
}

impl Command for AddColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let column = ColumnDeclaration::new(self.column, self.kind);
        edit_columns(ctx, self.scene, |columns, cells| {
            cells.add_column(&column)?;
            columns.push(column);
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match require_column_kind(self.kind) {
            Availability::Available => require_column_id_free(ctx, self.scene, &self.column),
            unavailable => unavailable,
        }
    }

    fn display_name(&self) -> String {
        format!("Add the column {}", self.column)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddColumn {
    const RISK: Risk = Risk::Undoable;
}
