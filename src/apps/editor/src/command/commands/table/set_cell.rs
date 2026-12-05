use super::{column_of, hold_table, require_column, require_row, row_id};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, TableAt};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Set one cell of a table, as text: a number column's cells are numbers
/// (`1.5`). Recompiles nothing: the table is read again. Consecutive values
/// in the same row merge into one undo entry - a key dragged moves its
/// position and its value - which `EndEntry` with the same key closes. A UiNode's input holding no table yet holds the rows it
/// declares first.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCell {
    pub table: TableAt,
    /// From 0.
    pub row: usize,
    /// The column's pin id.
    #[schemars(with = "String")]
    pub column: SlotId,
    pub text: String,
}

impl SetCell {
    pub fn coalesce_key(&self) -> CoalesceKey {
        CoalesceKey::TableRow {
            table: self.table.clone(),
            row: self.row,
        }
    }
}

impl Command for SetCell {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        hold_table(ctx, &self.table)?;
        let row = row_id(ctx.document, &self.table, self.row)?;
        let column = column_of(ctx.document, &self.table, &self.column)?.id;
        ctx.apply(Edit::SetCell {
            table: self.table,
            row,
            column,
            text: Some(self.text),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_column(ctx, &self.table, &self.column)
            .and_then(|| require_row(ctx, &self.table, self.row))
    }

    fn display_name(&self) -> String {
        format!("Set {} of row {}", self.column, self.row)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.coalesce_key(),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetCell {
    const RISK: Risk = Risk::Undoable;
}
