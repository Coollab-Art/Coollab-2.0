use super::{hold_table, require_row, row_id};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, TableAt};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove a row of a table, from 0. Recompiles nothing: the table is read
/// again.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRow {
    pub table: TableAt,
    pub row: usize,
}

impl Command for RemoveRow {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        hold_table(ctx, &self.table)?;
        let row = row_id(ctx.document, &self.table, self.row)?;
        ctx.apply(Edit::RemoveRow {
            table: self.table,
            row,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_row(ctx, &self.table, self.row)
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
