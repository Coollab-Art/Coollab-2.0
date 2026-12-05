use super::{counted_row_ids, edited_table, hold_table, new_id, scene_or_shown};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, TableAt};
use schemars::JsonSchema;
use serde::Deserialize;
use table::{Row, RowId};
use utils::Result;

/// Add a row to a table, each of its cells at its column's start - 0 for a
/// number - at `at` (from 0), or last. Recompiles nothing: the table is read
/// again.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRow {
    /// The table the Table tab shows when left out.
    #[serde(default)]
    pub table: Option<TableAt>,
    #[serde(default)]
    pub at: Option<usize>,
}

impl AddRow {
    fn table_or_shown(&self, ctx: &CommandContext) -> Result<TableAt> {
        match &self.table {
            Some(table) => Ok(table.clone()),
            None => scene_or_shown(ctx, None).map(TableAt::Scene),
        }
    }
}

impl Command for AddRow {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let table = self.table_or_shown(ctx)?;
        hold_table(ctx, &table)?;
        let count = edited_table(ctx.document, &table, counted_row_ids())?
            .rows
            .len();
        let row = Row {
            id: RowId::from_raw(new_id()?),
            cells: Default::default(),
        };
        ctx.apply(Edit::AddRow {
            table,
            row,
            at: self.at.unwrap_or(count),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let table = self.table_or_shown(ctx).and_then(|at| {
            let rows = edited_table(ctx.document, &at, counted_row_ids())?
                .rows
                .len();
            Ok((at, rows))
        });
        match (table, self.at) {
            (Ok(_), None) => Availability::Available,
            (Ok((_, rows)), Some(at)) if at <= rows => Availability::Available,
            (Ok((table, rows)), Some(_)) => Availability::unavailable(format!(
                "{table} has {rows} rows: add one at {rows} at most"
            )),
            (Err(error), _) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        "Add a row".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddRow {
    const RISK: Risk = Risk::Undoable;
}
