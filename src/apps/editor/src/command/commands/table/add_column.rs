use super::{authored_table, edit_columns};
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
    /// `"Number"`, `"Integer"` or `"Text"`.
    #[schemars(with = "String")]
    pub kind: TypeKind,
}

impl Command for AddColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let column = ColumnDeclaration {
            id: self.column,
            kind: self.kind,
            role: None,
            label: None,
        };
        edit_columns(ctx, self.scene, |columns, cells| {
            cells.add_column(&column)?;
            columns.push(column);
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match authored_table(ctx.document, self.scene) {
            Ok((table, _)) if table.columns.iter().any(|column| column.id == self.column) => {
                Availability::Unavailable {
                    reason: format!(
                        "table {} has a column `{}` already: give this one another id",
                        self.scene, self.column
                    ),
                }
            }
            Ok(_) => Availability::Available,
            Err(reason) => Availability::Unavailable { reason },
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
